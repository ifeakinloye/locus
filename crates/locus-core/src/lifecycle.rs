//! Operations on a paper as a whole: moving it between projects, resetting it, and removing it
//! in a way that can be undone. Each runs in one transaction and never touches the PDF.

use std::collections::HashSet;

use rusqlite::{Connection, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::dual_screening::{ScreeningRun, read_screening_runs, write_screening_run};
use crate::error::{LocusError, Result};
use crate::models::{ChatMessage, CriterionAssessment, Paper, ProposalStatus, StoredOcrWord};
use crate::store::{
    LocusStore, next_position, now_ts, read_assessments, read_chat_messages, read_ocr_pages,
    read_paper, require_paper, write_assessment, write_chat_message, write_ocr_page, write_paper,
};

/// Everything deleting a paper takes with it. Hand it to `restore_removed_paper` to undo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovedPaperBackup {
    pub paper: Paper,
    pub assessments: Vec<CriterionAssessment>,
    pub chat: Vec<ChatMessage>,
    pub runs: Vec<ScreeningRun>,
    pub ocr_pages: Vec<(usize, Vec<StoredOcrWord>)>,
}

impl LocusStore {
    /// Move a paper to another project. The analysis and the chosen exclusion criterion belong
    /// to the old project's protocol, so they are cleared, and undecided chat proposals are
    /// ignored. The reviewer's decision, note, chat, settled, pinned and OCR text stay. Moving a
    /// paper to the project it is already in changes nothing.
    pub fn move_paper_to_project(&self, paper_id: &str, target_project_id: &str) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if require_paper(&tx, paper_id)?.project_id == target_project_id {
            return Ok(());
        }
        let target_exists: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM projects WHERE id = ?1)",
            params![target_project_id],
            |r| r.get(0),
        )?;
        if !target_exists {
            return Err(LocusError::NotFound {
                entity: "project",
                id: target_project_id.to_string(),
            });
        }
        clear_analysis(&tx, paper_id)?;
        let last = next_position(&tx, target_project_id)?;
        tx.execute(
            "UPDATE papers
             SET project_id = ?1,
                 position = ?2,
                 user_exclusion_criterion_id = NULL,
                 exclusion_reason_cleared = user_decision IS 'exclude',
                 updated_at = ?3
             WHERE id = ?4",
            params![target_project_id, last, now_ts(), paper_id],
        )?;
        for mut message in read_chat_messages(&tx, paper_id)? {
            let Some(proposal) = &mut message.decision_proposal else {
                continue;
            };
            proposal.primary_criterion_id = None;
            if proposal.status == ProposalStatus::Pending {
                proposal.status = ProposalStatus::Ignored;
            }
            write_chat_message(&tx, &message)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Forget what the AI concluded: suggestion, reason, assessments with their citations,
    /// screening runs and any error. The paper is unscreened again. The reviewer's work, the
    /// chat and the OCR text stay.
    pub fn reset_paper_analysis(&self, paper_id: &str) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_paper(&tx, paper_id)?;
        clear_analysis(&tx, paper_id)?;
        tx.commit()?;
        Ok(())
    }

    /// Start the paper over: `reset_paper_analysis`, plus the reviewer's decision, note, chat,
    /// settled and pinned. The PDF path, titles and OCR text stay.
    pub fn reset_paper_screening(&self, paper_id: &str) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_paper(&tx, paper_id)?;
        clear_analysis(&tx, paper_id)?;
        tx.execute(
            "DELETE FROM chat_messages WHERE paper_id = ?1",
            params![paper_id],
        )?;
        tx.execute(
            "UPDATE papers
             SET user_decision = NULL,
                 user_exclusion_criterion_id = NULL,
                 user_note = NULL,
                 decision_updated_at = NULL,
                 exclusion_reason_cleared = 0,
                 settled = 0,
                 pinned = 0,
                 updated_at = ?1
             WHERE id = ?2",
            params![now_ts(), paper_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Delete the paper as `delete_paper` does, and return what was deleted. Usage records are
    /// not part of it, because they survive the deletion.
    pub fn remove_paper_with_backup(&self, paper_id: &str) -> Result<RemovedPaperBackup> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let backup = RemovedPaperBackup {
            paper: require_paper(&tx, paper_id)?,
            assessments: read_assessments(&tx, paper_id)?,
            chat: read_chat_messages(&tx, paper_id)?,
            runs: read_screening_runs(&tx, paper_id)?,
            ocr_pages: read_ocr_pages(&tx, paper_id)?,
        };
        tx.execute("DELETE FROM papers WHERE id = ?1", params![paper_id])?;
        tx.commit()?;
        Ok(backup)
    }

    /// Put a removed paper back as it was. If the paper is already there, nothing changes.
    /// Assessments of criteria deleted since the removal are dropped, as deleting a criterion
    /// would have dropped them. Fails if the paper's project no longer exists.
    pub fn restore_removed_paper(&self, backup: &RemovedPaperBackup) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let paper = &backup.paper;
        if read_paper(&tx, &paper.id)?.is_some() {
            return Ok(());
        }
        write_paper(&tx, paper)?;
        let criteria = tx
            .prepare("SELECT id FROM criteria WHERE project_id = ?1")?
            .query_map(params![paper.project_id], |r| r.get(0))?
            .collect::<rusqlite::Result<HashSet<String>>>()?;
        for assessment in &backup.assessments {
            if criteria.contains(&assessment.criterion_id) {
                write_assessment(&tx, assessment)?;
            }
        }
        for message in &backup.chat {
            write_chat_message(&tx, message)?;
        }
        for run in &backup.runs {
            write_screening_run(&tx, run)?;
        }
        for (page_index, words) in &backup.ocr_pages {
            write_ocr_page(&tx, &paper.id, *page_index, words)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Returns whether a paper has any reviewer or AI screening work attached to it.
    pub fn paper_has_screening_work(&self, paper_id: &str) -> Result<bool> {
        let conn = self.lock_conn()?;
        paper_has_screening_work_tx(&conn, paper_id)
    }

    /// Update only a paper's stored file path (preserving an existing original filename, OCR
    /// and screening records). Used when moving a project folder or restoring a trashed PDF.
    pub fn update_paper_file_path(&self, paper_id: &str, new_path: &str) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_paper(&tx, paper_id)?;
        let file_name = std::path::Path::new(new_path)
            .file_name()
            .and_then(|n| n.to_str());
        tx.execute(
            "UPDATE papers SET file_path = ?1, original_file_name = COALESCE(original_file_name, ?2), updated_at = ?3 WHERE id = ?4",
            params![new_path, file_name, now_ts(), paper_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Relink a paper to a new PDF path, clearing cached OCR pages so text is re-extracted from
    /// the replacement file. If `merge_duplicate_id` is supplied, that row must have no screening
    /// work and is deleted atomically in the same transaction.
    pub fn relink_paper_pdf(
        &self,
        paper_id: &str,
        new_path: &str,
        merge_duplicate_id: Option<&str>,
    ) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_paper(&tx, paper_id)?;
        if let Some(dup_id) = merge_duplicate_id {
            if dup_id == paper_id {
                return Err(LocusError::Invalid(
                    "cannot merge a paper into itself".into(),
                ));
            }
            require_paper(&tx, dup_id)?;
            if paper_has_screening_work_tx(&tx, dup_id)? {
                return Err(LocusError::Invalid(
                    "another paper with screening work already uses that PDF".into(),
                ));
            }
            tx.execute("DELETE FROM papers WHERE id = ?1", params![dup_id])?;
        }
        let file_name = std::path::Path::new(new_path)
            .file_name()
            .and_then(|n| n.to_str());
        tx.execute(
            "UPDATE papers
             SET file_path = ?1,
                 original_file_name = ?2,
                 updated_at = ?3
             WHERE id = ?4",
            params![new_path, file_name, now_ts(), paper_id],
        )?;
        tx.execute(
            "DELETE FROM paper_ocr_pages WHERE paper_id = ?1",
            params![paper_id],
        )?;
        tx.commit()?;
        Ok(())
    }
}

fn paper_has_screening_work_tx(conn: &Connection, paper_id: &str) -> Result<bool> {
    let paper = require_paper(conn, paper_id)?;
    let has_row_work = paper.user_decision.is_some()
        || paper.user_exclusion_criterion_id.is_some()
        || paper
            .user_note
            .as_deref()
            .is_some_and(|n| !n.trim().is_empty())
        || paper.ai_suggestion.is_some()
        || paper.ai_reason.is_some()
        || paper.last_analyzed_at.is_some()
        || paper.settled
        || paper.pinned;
    if has_row_work {
        return Ok(true);
    }
    let has_related: bool = conn.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM criterion_assessments WHERE paper_id = ?1
            UNION ALL
            SELECT 1 FROM chat_messages WHERE paper_id = ?1
            UNION ALL
            SELECT 1 FROM screening_runs WHERE paper_id = ?1
        )",
        params![paper_id],
        |r| r.get(0),
    )?;
    Ok(has_related)
}

fn clear_analysis(conn: &Connection, paper_id: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM criterion_assessments WHERE paper_id = ?1",
        params![paper_id],
    )?;
    conn.execute(
        "DELETE FROM screening_runs WHERE paper_id = ?1",
        params![paper_id],
    )?;
    conn.execute(
        "UPDATE papers
         SET status = 'unscreened',
             ai_suggestion = NULL,
             ai_reason = NULL,
             ai_primary_criterion_id = NULL,
             error_message = NULL,
             last_analyzed_at = NULL,
             updated_at = ?1
         WHERE id = ?2",
        params![now_ts(), paper_id],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CriterionKind, Decision};

    #[test]
    fn relink_clears_ocr_and_merges_untouched_duplicate_only() {
        let store = LocusStore::open_in_memory().unwrap();
        let project = store.create_project("Review", "").unwrap();
        let primary = store
            .add_paper(&project.id, "Primary", "/old/path.pdf", 4)
            .unwrap();
        let ocr_word = StoredOcrWord {
            text: "hello".into(),
            x: 0.1,
            y: 0.2,
            w: 0.1,
            h: 0.03,
        };
        store
            .save_paper_ocr_page(&primary.id, 0, &[ocr_word])
            .unwrap();

        let untouched_dup = store
            .add_paper(&project.id, "Auto imported", "/new/renamed.pdf", 4)
            .unwrap();
        store
            .relink_paper_pdf(&primary.id, "/new/renamed.pdf", Some(&untouched_dup.id))
            .unwrap();

        let updated = store.get_paper(&primary.id).unwrap().unwrap();
        assert_eq!(updated.file_path, "/new/renamed.pdf");
        assert_eq!(updated.original_file_name.as_deref(), Some("renamed.pdf"));
        assert!(store.load_paper_ocr_pages(&primary.id).unwrap().is_empty());
        assert!(store.get_paper(&untouched_dup.id).unwrap().is_none());

        let screened_dup = store
            .add_paper(&project.id, "Screened dup", "/other/screened.pdf", 4)
            .unwrap();
        store
            .update_paper_user_decision(
                &screened_dup.id,
                &crate::models::ReviewerDecision {
                    decision: Some(Decision::Include),
                    ..Default::default()
                },
            )
            .unwrap();

        let err = store.relink_paper_pdf(
            &primary.id,
            "/other/screened.pdf",
            Some(&screened_dup.id),
        );
        assert!(err.is_err());
        assert_eq!(
            store.get_paper(&primary.id).unwrap().unwrap().file_path,
            "/new/renamed.pdf"
        );
        assert!(store.get_paper(&screened_dup.id).unwrap().is_some());

        let _criterion = store
            .add_criterion(&project.id, "Adults", "", CriterionKind::Inclusion, true)
            .unwrap();
        assert!(store.paper_has_screening_work(&screened_dup.id).unwrap());
        assert!(!store.paper_has_screening_work(&primary.id).unwrap());
    }

    #[test]
    fn update_paper_file_path_preserves_existing_original_file_name() {
        let store = LocusStore::open_in_memory().unwrap();
        let project = store.create_project("Review", "").unwrap();
        let paper = store
            .add_paper(
                &project.id,
                "Paper",
                "/old/00006454-201602000-00004.pdf",
                4,
            )
            .unwrap();
        assert_eq!(paper.original_file_name, None);

        store
            .update_paper_file_path(&paper.id, "/managed/00006454-201602000-00004.pdf")
            .unwrap();
        let after_first = store.get_paper(&paper.id).unwrap().unwrap();
        assert_eq!(
            after_first.file_path,
            "/managed/00006454-201602000-00004.pdf"
        );
        assert_eq!(
            after_first.original_file_name.as_deref(),
            Some("00006454-201602000-00004.pdf")
        );

        // Moving the project folder after auto-rename must keep the original filename.
        store
            .update_paper_file_path(&paper.id, "/moved/Urbańska et al., 2016.pdf")
            .unwrap();
        let after_move = store.get_paper(&paper.id).unwrap().unwrap();
        assert_eq!(after_move.file_path, "/moved/Urbańska et al., 2016.pdf");
        assert_eq!(
            after_move.original_file_name.as_deref(),
            Some("00006454-201602000-00004.pdf")
        );
    }
}
