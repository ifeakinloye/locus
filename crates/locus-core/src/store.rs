//! SQLite persistence layer for Locus (WAL mode, foreign keys, busy timeout, 0600 permissions).
//! Patterns adapted from the earlier Locus prototype.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::Utc;
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use uuid::Uuid;

use crate::dual_screening::{ScreenerSlot, ScreeningRun, read_screening_runs, write_screening_run};
use crate::error::{LocusError, Result};
use crate::models::{
    ChatMessage, ChatRole, Criterion, CriterionAssessment, CriterionKind, CriterionVerdict,
    Decision, DecisionChangeProposal, Flag, FlagPolarity, Paper, PaperStatus, Project,
    ProposalStatus, ReviewerDecision, StoredOcrWord, VerifiedCitation, normalize_criterion_options,
};
use crate::schema::{CURRENT_SCHEMA_VERSION, INIT_SCHEMA_SQL, run_migrations};

pub const DEFAULT_MAX_BACKUPS: usize = 30;
const MAX_PRE_MIGRATION_BACKUPS: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupResult {
    pub path: PathBuf,
    pub pruned: usize,
}

pub struct LocusStore {
    conn: Mutex<Connection>,
    db_path: Option<PathBuf>,
}

impl LocusStore {
    /// Where the app keeps its database on this platform:
    /// `~/Library/Application Support/Locus` on macOS, `%APPDATA%\Locus` on Windows, and
    /// `$XDG_DATA_HOME/locus` or `~/.local/share/locus` elsewhere.
    pub fn default_db_path() -> PathBuf {
        let home = || std::env::home_dir().unwrap_or_default();
        let env_dir = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let dir = if cfg!(target_os = "macos") {
            home().join("Library/Application Support/Locus")
        } else if cfg!(windows) {
            env_dir("APPDATA")
                .unwrap_or_else(|| home().join("AppData").join("Roaming"))
                .join("Locus")
        } else {
            env_dir("XDG_DATA_HOME")
                .unwrap_or_else(|| home().join(".local/share"))
                .join("locus")
        };
        dir.join("locus.db")
    }

    pub fn open(path: &Path) -> Result<Self> {
        if path == Path::new(":memory:") {
            return Self::open_in_memory();
        }
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        let existed_nonempty = path.exists()
            && std::fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false);
        let conn = Connection::open(path).map_err(map_open_error)?;
        // Before the first write, because SQLite copies the file's mode to the -wal and -shm files.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        if existed_nonempty {
            run_quick_check(&conn)?;
            let old_version: i64 = conn
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .map_err(map_open_error)?;
            if old_version > CURRENT_SCHEMA_VERSION {
                return Err(LocusError::Invalid(format!(
                    "This library uses a newer format (v{old_version}) than this version of Locus supports (v{CURRENT_SCHEMA_VERSION}). Update Locus to open it."
                )));
            }
            if old_version < CURRENT_SCHEMA_VERSION {
                create_pre_migration_backup(&conn, path, old_version)?;
            }
        }
        conn.execute_batch(INIT_SCHEMA_SQL)?;
        run_migrations(&conn)?;
        conn.execute_batch(&format!("PRAGMA user_version = {CURRENT_SCHEMA_VERSION};"))?;
        Ok(Self {
            conn: Mutex::new(conn),
            db_path: Some(path.to_path_buf()),
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(INIT_SCHEMA_SQL)?;
        run_migrations(&conn)?;
        conn.execute_batch(&format!("PRAGMA user_version = {CURRENT_SCHEMA_VERSION};"))?;
        Ok(Self {
            conn: Mutex::new(conn),
            db_path: None,
        })
    }

    /// Directory holding daily SQLite backups next to the database file, or `None` for `:memory:`.
    pub fn backup_dir(&self) -> Option<PathBuf> {
        let path = self.db_path.as_ref()?;
        let parent = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        Some(parent.join("backups"))
    }

    /// List existing `locus-*.db` backup files newest first.
    pub fn list_backups(&self) -> Result<Vec<PathBuf>> {
        let Some(dir) = self.backup_dir() else {
            return Ok(Vec::new());
        };
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut files: Vec<PathBuf> = Vec::new();
        for entry in std::fs::read_dir(&dir)? {
            let path = entry?.path();
            if is_backup_file(&path) {
                files.push(path);
            }
        }
        sort_backups_newest_first(&mut files);
        Ok(files)
    }

    /// Create an idempotent daily SQLite snapshot via `VACUUM INTO` and prune backups older than `max_keep`.
    /// Returns `Ok(None)` for in-memory databases or when today's backup already exists.
    pub fn create_rolling_backup(&self, max_keep: usize) -> Result<Option<PathBuf>> {
        Ok(self
            .create_rolling_backup_detailed(max_keep)?
            .map(|r| r.path))
    }

    /// Same as [`Self::create_rolling_backup`], returning both the created path and how many old files were pruned.
    pub fn create_rolling_backup_detailed(&self, max_keep: usize) -> Result<Option<BackupResult>> {
        let Some(dir) = self.backup_dir() else {
            return Ok(None);
        };
        std::fs::create_dir_all(&dir)?;

        let filename = format!("locus-{}.db", Utc::now().format("%Y-%m-%d"));
        let dest = dir.join(&filename);
        if dest.exists() {
            prune_old_backups(&dir, max_keep)?;
            return Ok(None);
        }

        let tmp = dir.join(format!(".{filename}.tmp"));
        if tmp.exists() {
            let _ = std::fs::remove_file(&tmp);
        }
        let tmp_str = tmp
            .to_str()
            .ok_or_else(|| LocusError::Invalid("backup path is not valid UTF-8".into()))?;
        let vacuum_result = self
            .lock_conn()?
            .execute("VACUUM INTO ?1", params![tmp_str]);
        if let Err(err) = vacuum_result {
            let _ = std::fs::remove_file(&tmp);
            return Err(err.into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        if let Err(err) = std::fs::rename(&tmp, &dest) {
            let _ = std::fs::remove_file(&tmp);
            return Err(err.into());
        }

        let pruned = prune_old_backups(&dir, max_keep)?;
        Ok(Some(BackupResult { path: dest, pruned }))
    }

    pub(crate) fn diagnostic_counts(&self) -> Result<(i64, usize, usize, usize)> {
        let conn = self.lock_conn()?;
        let schema_version: i64 =
            conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let project_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0))?;
        let paper_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM papers", [], |r| r.get(0))?;
        let ocr_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM paper_ocr_pages", [], |r| r.get(0))?;
        Ok((
            schema_version,
            project_count.max(0) as usize,
            paper_count.max(0) as usize,
            ocr_count.max(0) as usize,
        ))
    }

    pub(crate) fn lock_conn(&self) -> Result<std::sync::MutexGuard<'_, Connection>> {
        self.conn.lock().map_err(|_| LocusError::LockPoisoned)
    }

    // -------------------------------------------------------------------------
    // Projects
    // -------------------------------------------------------------------------

    pub fn create_project(&self, name: &str, protocol_text: &str) -> Result<Project> {
        let conn = self.lock_conn()?;
        let now = now_ts();
        let project = Project {
            id: Uuid::new_v4().to_string(),
            name: name.trim().to_string(),
            protocol_text: protocol_text.to_string(),
            created_at: now,
            updated_at: now,
            symbol: None,
            covidence_url: None,
            folder_path: None,
            hide_ai_until_decided: false,
        };
        conn.execute(
            "INSERT INTO projects (id, name, protocol_text, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                project.id,
                project.name,
                project.protocol_text,
                project.created_at,
                project.updated_at,
            ],
        )?;
        Ok(project)
    }

    pub fn list_projects(&self) -> Result<Vec<Project>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {PROJECT_COLUMNS} FROM projects ORDER BY created_at ASC, rowid ASC"
        ))?;
        let rows = stmt.query_map([], map_project)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(LocusError::from)
    }

    pub fn get_project(&self, id: &str) -> Result<Option<Project>> {
        let conn = self.lock_conn()?;
        conn.query_row(
            &format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE id = ?1"),
            params![id],
            map_project,
        )
        .optional()
        .map_err(LocusError::from)
    }

    pub fn update_project_protocol(&self, id: &str, protocol_text: &str) -> Result<()> {
        let conn = self.lock_conn()?;
        let changed = conn.execute(
            "UPDATE projects SET protocol_text = ?1, updated_at = ?2 WHERE id = ?3",
            params![protocol_text, now_ts(), id],
        )?;
        require_found(changed, "project", id)
    }

    pub fn update_project(&self, id: &str, name: &str, protocol_text: &str) -> Result<()> {
        let changed = self.lock_conn()?.execute(
            "UPDATE projects SET name = ?1, protocol_text = ?2, updated_at = ?3 WHERE id = ?4",
            params![name.trim(), protocol_text, now_ts(), id],
        )?;
        require_found(changed, "project", id)
    }

    /// Set the project's short mark, such as an emoji. `None` or blank clears it.
    pub fn set_project_symbol(&self, id: &str, symbol: Option<&str>) -> Result<()> {
        let changed = self.lock_conn()?.execute(
            "UPDATE projects SET symbol = ?1, updated_at = ?2 WHERE id = ?3",
            params![non_blank(symbol), now_ts(), id],
        )?;
        require_found(changed, "project", id)
    }

    /// `None` or blank clears the link.
    pub fn set_project_covidence_url(&self, id: &str, url: Option<&str>) -> Result<()> {
        let changed = self.lock_conn()?.execute(
            "UPDATE projects SET covidence_url = ?1, updated_at = ?2 WHERE id = ?3",
            params![non_blank(url), now_ts(), id],
        )?;
        require_found(changed, "project", id)
    }

    /// `None` or blank unlinks the folder. The path is saved untrimmed, because a folder name
    /// may end in a space.
    pub fn set_project_folder_path(&self, id: &str, folder_path: Option<&str>) -> Result<()> {
        let folder_path = folder_path.filter(|p| !p.trim().is_empty());
        let changed = self.lock_conn()?.execute(
            "UPDATE projects SET folder_path = ?1, updated_at = ?2 WHERE id = ?3",
            params![folder_path, now_ts(), id],
        )?;
        require_found(changed, "project", id)
    }

    /// Control whether AI screening suggestions are hidden until the human reviewer decides.
    pub fn set_project_hide_ai_until_decided(&self, id: &str, hide: bool) -> Result<()> {
        let changed = self.lock_conn()?.execute(
            "UPDATE projects SET hide_ai_until_decided = ?1, updated_at = ?2 WHERE id = ?3",
            params![i32::from(hide), now_ts(), id],
        )?;
        require_found(changed, "project", id)
    }

    /// Deletes the project and everything in it except its usage records.
    pub fn delete_project(&self, id: &str) -> Result<bool> {
        let conn = self.lock_conn()?;
        let changed = conn.execute("DELETE FROM projects WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }

    // -------------------------------------------------------------------------
    // Criteria (ordered)
    // -------------------------------------------------------------------------

    /// Replace the whole list with new criteria under new IDs. This deletes every criterion
    /// assessment in the project, so edit a reviewed protocol with `update_criterion`,
    /// `add_criterion`, `delete_criterion` and `reorder_criteria` instead.
    pub fn replace_criteria(
        &self,
        project_id: &str,
        items: &[(String, String, CriterionKind, bool)],
    ) -> Result<Vec<Criterion>> {
        let with_options: Vec<(String, String, CriterionKind, Vec<String>, bool)> = items
            .iter()
            .map(|(title, description, kind, approved)| {
                (
                    title.clone(),
                    description.clone(),
                    *kind,
                    Vec::new(),
                    *approved,
                )
            })
            .collect();
        self.replace_criteria_with_options(project_id, &with_options)
    }

    /// Replace the whole list with new criteria (including options for `OneOf` criteria) under
    /// new IDs.
    pub fn replace_criteria_with_options(
        &self,
        project_id: &str,
        items: &[(String, String, CriterionKind, Vec<String>, bool)],
    ) -> Result<Vec<Criterion>> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM criteria WHERE project_id = ?1",
            params![project_id],
        )?;
        let mut created = Vec::with_capacity(items.len());
        for (idx, (title, description, kind, options, approved)) in items.iter().enumerate() {
            let cleaned_options = normalize_criterion_options(options);
            let options_json = serde_json::to_string(&cleaned_options)?;
            let c = Criterion {
                id: Uuid::new_v4().to_string(),
                project_id: project_id.to_string(),
                position: idx as i32,
                title: title.trim().to_string(),
                description: description.trim().to_string(),
                kind: *kind,
                options: cleaned_options,
                approved: *approved,
            };
            tx.execute(
                "INSERT INTO criteria (id, project_id, position, title, description, kind, options_json, approved)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    c.id,
                    c.project_id,
                    c.position,
                    c.title,
                    c.description,
                    c.kind.as_str(),
                    options_json,
                    i32::from(c.approved),
                ],
            )?;
            created.push(c);
        }
        tx.commit()?;
        Ok(created)
    }

    pub fn add_criterion(
        &self,
        project_id: &str,
        title: &str,
        description: &str,
        kind: CriterionKind,
        approved: bool,
    ) -> Result<Criterion> {
        self.add_criterion_with_options(project_id, title, description, kind, &[], approved)
    }

    pub fn add_criterion_with_options(
        &self,
        project_id: &str,
        title: &str,
        description: &str,
        kind: CriterionKind,
        options: &[String],
        approved: bool,
    ) -> Result<Criterion> {
        let conn = self.lock_conn()?;
        let next_pos: i32 = conn
            .query_row(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM criteria WHERE project_id = ?1",
                params![project_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let cleaned_options = normalize_criterion_options(options);
        let options_json = serde_json::to_string(&cleaned_options)?;
        let c = Criterion {
            id: Uuid::new_v4().to_string(),
            project_id: project_id.to_string(),
            position: next_pos,
            title: title.trim().to_string(),
            description: description.trim().to_string(),
            kind,
            options: cleaned_options,
            approved,
        };
        conn.execute(
            "INSERT INTO criteria (id, project_id, position, title, description, kind, options_json, approved)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                c.id,
                c.project_id,
                c.position,
                c.title,
                c.description,
                c.kind.as_str(),
                options_json,
                i32::from(c.approved),
            ],
        )?;
        Ok(c)
    }

    pub fn list_criteria(&self, project_id: &str) -> Result<Vec<Criterion>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, project_id, position, title, description, kind, approved, options_json
             FROM criteria WHERE project_id = ?1 ORDER BY position ASC",
        )?;
        let rows = stmt.query_map(params![project_id], map_criterion)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(LocusError::from)
    }

    /// Save edits to a criterion's text, kind, options and approval. Its position and
    /// assessments stay. A change to the title, description, kind or options is timestamped,
    /// for stale evidence.
    pub fn update_criterion(&self, criterion: &Criterion) -> Result<()> {
        let cleaned_options = normalize_criterion_options(&criterion.options);
        let options_json = serde_json::to_string(&cleaned_options)?;
        let changed = self.lock_conn()?.execute(
            // The right-hand sides read the row as it was before this update.
            "UPDATE criteria
             SET updated_at = CASE
                     WHEN title != ?1 OR description != ?2 OR kind != ?3 OR options_json != ?4 THEN ?7
                     ELSE updated_at
                 END,
                 title = ?1, description = ?2, kind = ?3, options_json = ?4, approved = ?5
             WHERE id = ?6",
            params![
                criterion.title.trim(),
                criterion.description.trim(),
                criterion.kind.as_str(),
                options_json,
                i32::from(criterion.approved),
                criterion.id,
                now_ts(),
            ],
        )?;
        require_found(changed, "criterion", &criterion.id)
    }

    /// Update only a criterion's allowed options list (for `CriterionKind::OneOf`). Changing
    /// the options bumps `updated_at` so stale-evidence checks trigger.
    pub fn set_criterion_options(&self, criterion_id: &str, options: &[String]) -> Result<()> {
        let cleaned_options = normalize_criterion_options(options);
        let options_json = serde_json::to_string(&cleaned_options)?;
        let changed = self.lock_conn()?.execute(
            "UPDATE criteria
             SET updated_at = CASE
                     WHEN options_json != ?1 THEN ?3
                     ELSE updated_at
                 END,
                 options_json = ?1
             WHERE id = ?2",
            params![options_json, criterion_id, now_ts()],
        )?;
        require_found(changed, "criterion", criterion_id)
    }

    /// When each criterion's title, description or kind last changed, by criterion ID. Zero
    /// means never. Compare with `is_criterion_stale`.
    pub fn list_criterion_updated_times(&self, project_id: &str) -> Result<HashMap<String, i64>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare("SELECT id, updated_at FROM criteria WHERE project_id = ?1")?;
        let rows = stmt.query_map(params![project_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<HashMap<_, _>>>()
            .map_err(LocusError::from)
    }

    /// Count papers explicitly excluded by `criterion_id`.
    pub fn count_papers_excluded_by_criterion(&self, criterion_id: &str) -> Result<usize> {
        let count: i64 = self.lock_conn()?.query_row(
            "SELECT COUNT(*) FROM papers
             WHERE user_decision = 'exclude' AND user_exclusion_criterion_id = ?1",
            params![criterion_id],
            |r| r.get(0),
        )?;
        Ok(count.max(0) as usize)
    }

    /// Delete a criterion and atomically handle papers excluded by it.
    /// - If `replacement_criterion_id` is `Some(rep_id)`, affected excluded papers are reassigned
    ///   to `rep_id` with `exclusion_reason_cleared = 0`.
    /// - If `None`, affected excluded papers have `user_exclusion_criterion_id` cleared and
    ///   `exclusion_reason_cleared = 1` so exports report `"Unspecified reason"` instead of
    ///   silently falling back to an AI criterion.
    ///
    /// Returns the number of human-excluded papers affected.
    pub fn delete_criterion_with_reassignment(
        &self,
        criterion_id: &str,
        replacement_criterion_id: Option<&str>,
    ) -> Result<usize> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let project_id: String = tx
            .query_row(
                "SELECT project_id FROM criteria WHERE id = ?1",
                params![criterion_id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| LocusError::NotFound {
                entity: "criterion",
                id: criterion_id.to_string(),
            })?;
        if let Some(rep_id) = replacement_criterion_id {
            if rep_id == criterion_id {
                return Err(LocusError::Invalid(
                    "replacement criterion must differ from the deleted criterion".into(),
                ));
            }
            let rep_project: Option<String> = tx
                .query_row(
                    "SELECT project_id FROM criteria WHERE id = ?1",
                    params![rep_id],
                    |r| r.get(0),
                )
                .optional()?;
            match rep_project {
                Some(ref pid) if pid == &project_id => {}
                Some(_) => {
                    return Err(LocusError::Invalid(
                        "replacement criterion belongs to a different project".into(),
                    ));
                }
                None => {
                    return Err(LocusError::NotFound {
                        entity: "criterion",
                        id: rep_id.to_string(),
                    });
                }
            }
        }
        let ts = now_ts();
        let iso = now_iso();
        let affected = tx.execute(
            "UPDATE papers
             SET user_exclusion_criterion_id = ?1,
                 exclusion_reason_cleared = CASE WHEN ?1 IS NULL THEN 1 ELSE 0 END,
                 decision_updated_at = ?2,
                 updated_at = ?3
             WHERE user_decision = 'exclude' AND user_exclusion_criterion_id = ?4",
            params![replacement_criterion_id, iso, ts, criterion_id],
        )?;
        // Also clear any stale reference left on non-excluded papers.
        tx.execute(
            "UPDATE papers
             SET user_exclusion_criterion_id = NULL,
                 updated_at = ?1
             WHERE user_decision IS NOT 'exclude' AND user_exclusion_criterion_id = ?2",
            params![ts, criterion_id],
        )?;
        tx.execute("DELETE FROM criteria WHERE id = ?1", params![criterion_id])?;
        tx.commit()?;
        Ok(affected)
    }

    /// Deletes the criterion and its assessments. Any excluded papers that cited it are marked
    /// as having no specific exclusion reason so exports never fall back to an AI criterion.
    pub fn delete_criterion(&self, id: &str) -> Result<bool> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ts = now_ts();
        let iso = now_iso();
        tx.execute(
            "UPDATE papers
             SET user_exclusion_criterion_id = NULL,
                 exclusion_reason_cleared = 1,
                 decision_updated_at = ?1,
                 updated_at = ?2
             WHERE user_decision = 'exclude' AND user_exclusion_criterion_id = ?3",
            params![iso, ts, id],
        )?;
        tx.execute(
            "UPDATE papers
             SET user_exclusion_criterion_id = NULL,
                 updated_at = ?1
             WHERE user_decision IS NOT 'exclude' AND user_exclusion_criterion_id = ?2",
            params![ts, id],
        )?;
        let changed = tx.execute("DELETE FROM criteria WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(changed > 0)
    }

    /// Put the project's criteria in the given order. `ordered_ids` must name each of them
    /// exactly once, otherwise nothing changes.
    pub fn reorder_criteria(&self, project_id: &str, ordered_ids: &[String]) -> Result<()> {
        self.set_positions("criteria", "criterion", project_id, ordered_ids)
    }

    /// Save the reviewer's manual order of a project's papers, the settled ones included.
    /// `ordered_paper_ids` must name each of them exactly once, otherwise nothing changes.
    pub fn reorder_papers(&self, project_id: &str, ordered_paper_ids: &[String]) -> Result<()> {
        self.set_positions("papers", "paper", project_id, ordered_paper_ids)
    }

    fn set_positions(
        &self,
        table: &'static str,
        noun: &'static str,
        project_id: &str,
        ordered_ids: &[String],
    ) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let mut current = tx
            .prepare(&format!("SELECT id FROM {table} WHERE project_id = ?1"))?
            .query_map(params![project_id], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        let mut requested = ordered_ids.to_vec();
        current.sort();
        requested.sort();
        if current != requested {
            return Err(LocusError::Invalid(format!(
                "the new order must contain every {noun} in the project exactly once"
            )));
        }
        for (position, id) in ordered_ids.iter().enumerate() {
            tx.execute(
                &format!("UPDATE {table} SET position = ?1 WHERE id = ?2"),
                params![position as i32, id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Papers
    // -------------------------------------------------------------------------

    pub fn add_paper(
        &self,
        project_id: &str,
        title: &str,
        file_path: &str,
        page_count: u32,
    ) -> Result<Paper> {
        let mut paper = new_paper(project_id, title, file_path, page_count);
        let conn = self.lock_conn()?;
        paper.position = next_position(&conn, project_id)?;
        write_paper(&conn, &paper)?;
        Ok(paper)
    }

    pub fn list_papers(&self, project_id: &str) -> Result<Vec<Paper>> {
        read_papers(&*self.lock_conn()?, project_id)
    }

    pub fn get_paper(&self, paper_id: &str) -> Result<Option<Paper>> {
        read_paper(&*self.lock_conn()?, paper_id)
    }

    pub fn set_paper_settled(&self, paper_id: &str, settled: bool) -> Result<()> {
        let changed = self.lock_conn()?.execute(
            "UPDATE papers SET settled = ?1, updated_at = ?2 WHERE id = ?3",
            params![settled, now_ts(), paper_id],
        )?;
        require_found(changed, "paper", paper_id)
    }

    pub fn set_paper_pinned(&self, paper_id: &str, pinned: bool) -> Result<()> {
        let changed = self.lock_conn()?.execute(
            "UPDATE papers SET pinned = ?1, updated_at = ?2 WHERE id = ?3",
            params![pinned, now_ts(), paper_id],
        )?;
        require_found(changed, "paper", paper_id)
    }

    /// Only update bibliographic fields. A relink invalidates an in-flight extraction.
    pub fn save_bibliography(&self, paper: &Paper) -> Result<()> {
        let changed = self.lock_conn()?.execute(
            "UPDATE papers SET authors_year = ?1, full_title = ?2, authors = ?3, journal = ?4,
             published_date = ?5, doi = ?6, covidence_id = ?7, updated_at = ?8
             WHERE id = ?9 AND file_path = ?10",
            params![paper.authors_year, paper.full_title, paper.authors, paper.journal,
                    paper.published_date, paper.doi, paper.covidence_id, now_ts(),
                    paper.id, paper.file_path],
        )?;
        require_found(changed, "paper", &paper.id)
    }

    /// Called under the folder scan lock. Link first so the old file stays reachable
    /// through a database failure, and a pre-existing destination is never overwritten.
    pub fn rename_managed_pdf(&self, paper: &mut Paper, folder: &Path, stem: &str) -> Result<bool> {
        let source = Path::new(&paper.file_path);
        if source.as_os_str().is_empty()
            || !source.extension().is_some_and(|x| x.eq_ignore_ascii_case("pdf"))
        {
            return Ok(false);
        }
        let Some(source_parent) = source.parent() else {
            return Ok(false);
        };
        let canonical_parent = std::fs::canonicalize(source_parent)
            .unwrap_or_else(|_| source_parent.to_path_buf());
        let canonical_folder =
            std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
        if canonical_parent != canonical_folder || !source.symlink_metadata()?.is_file() {
            return Ok(false);
        }
        if stem.is_empty() || Path::new(stem).file_name() != Some(stem.as_ref()) {
            return Err(LocusError::Invalid("Invalid PDF name".into()));
        }
        let conn = self.lock_conn()?;
        let exclusive: bool = conn.query_row(
            "SELECT count(*) = 1 AND count(CASE WHEN id = ?1 THEN 1 END) = 1 FROM papers WHERE file_path = ?2",
            params![paper.id, paper.file_path],
            |row| row.get(0),
        )?;
        if !exclusive {
            return Ok(false);
        }
        let canonical_source = std::fs::canonicalize(source).ok();
        let mut n = 1;
        let dest = loop {
            let name = if n == 1 {
                format!("{stem}.pdf")
            } else {
                format!("{stem} ({n}).pdf")
            };
            let dest = folder.join(name);
            let canonical_dest = dest
                .parent()
                .map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()))
                .zip(dest.file_name())
                .map(|(p, f)| p.join(f));
            if dest == source || (canonical_source.is_some() && canonical_dest == canonical_source) {
                return Ok(false);
            }
            match std::fs::hard_link(source, &dest) {
                Ok(()) => break dest,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 10000 => n += 1,
                Err(_) => return Ok(false),
            }
        };
        let original = paper
            .original_file_name
            .clone()
            .or_else(|| source.file_name()?.to_str().map(str::to_owned));
        let path = dest.display().to_string();
        let update = conn
            .execute(
                "UPDATE papers SET file_path = ?1, original_file_name = COALESCE(original_file_name, ?2) WHERE id = ?3 AND file_path = ?4",
                params![path, original, paper.id, paper.file_path],
            )
            .map_err(LocusError::from)
            .and_then(|changed| require_found(changed, "paper", &paper.id));
        if let Err(e) = update {
            let _ = std::fs::remove_file(dest);
            return Err(e);
        }
        let removed = std::fs::remove_file(source);
        paper.file_path = path;
        paper.original_file_name = original;
        removed?;
        Ok(true)
    }

    /// Set the short citation and full title. `None` or blank clears the field.
    pub fn set_paper_citation(
        &self,
        paper_id: &str,
        authors_year: Option<&str>,
        full_title: Option<&str>,
    ) -> Result<()> {
        let changed = self.lock_conn()?.execute(
            "UPDATE papers SET authors_year = ?1, full_title = ?2, updated_at = ?3 WHERE id = ?4",
            params![
                non_blank(authors_year),
                non_blank(full_title),
                now_ts(),
                paper_id
            ],
        )?;
        require_found(changed, "paper", paper_id)
    }

    /// `true` records "no specific criterion" and drops any chosen one. It is an error unless
    /// the reviewer has excluded the paper. `false` lets exports suggest the AI's reason again.
    /// Saving a decision afterwards sets the flag from that decision.
    pub fn set_paper_exclusion_reason_cleared(&self, paper_id: &str, cleared: bool) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let paper = require_paper(&tx, paper_id)?;
        if cleared && paper.user_decision != Some(Decision::Exclude) {
            return Err(LocusError::Invalid(
                "only an excluded paper can have its exclusion reason cleared".into(),
            ));
        }
        tx.execute(
            "UPDATE papers
             SET exclusion_reason_cleared = ?1,
                 user_exclusion_criterion_id =
                     CASE WHEN ?1 THEN NULL ELSE user_exclusion_criterion_id END,
                 decision_updated_at =
                     CASE WHEN ?1 AND user_exclusion_criterion_id IS NOT NULL THEN ?3 ELSE decision_updated_at END,
                 updated_at = ?2
             WHERE id = ?4",
            params![cleared, now_ts(), now_iso(), paper_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Change the title, the page count, or both. `None` keeps the stored value.
    pub fn update_paper_metadata(
        &self,
        paper_id: &str,
        title: Option<&str>,
        page_count: Option<u32>,
    ) -> Result<()> {
        let changed = self.lock_conn()?.execute(
            "UPDATE papers
             SET title = COALESCE(?1, title),
                 page_count = COALESCE(?2, page_count),
                 updated_at = ?3
             WHERE id = ?4",
            params![title.map(str::trim), page_count, now_ts(), paper_id],
        )?;
        require_found(changed, "paper", paper_id)
    }

    pub fn set_paper_status(
        &self,
        paper_id: &str,
        status: PaperStatus,
        error_message: Option<&str>,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        let changed = conn.execute(
            "UPDATE papers SET status = ?1, error_message = ?2, updated_at = ?3 WHERE id = ?4",
            params![status.as_str(), error_message, now_ts(), paper_id],
        )?;
        require_found(changed, "paper", paper_id)
    }

    /// Same as `set_paper_status`.
    pub fn update_paper_status(
        &self,
        paper_id: &str,
        status: PaperStatus,
        error_message: Option<&str>,
    ) -> Result<()> {
        self.set_paper_status(paper_id, status, error_message)
    }

    /// Record the AI's screening recommendation. Never alters `user_decision`.
    pub fn set_ai_suggestion(
        &self,
        paper_id: &str,
        suggestion: Decision,
        reason: &str,
        primary_criterion_id: Option<&str>,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        write_ai_suggestion(&conn, paper_id, suggestion, reason, primary_criterion_id)
    }

    /// Store a finished analysis: the suggestion, plus `assessments` in place of all earlier
    /// ones for this paper. Either everything is saved or nothing is. Never alters
    /// `user_decision`.
    pub fn update_paper_ai_result(
        &self,
        paper_id: &str,
        suggestion: Decision,
        reason: &str,
        primary_criterion_id: Option<&str>,
        assessments: &[CriterionAssessment],
    ) -> Result<()> {
        if let Some(other) = assessments.iter().find(|a| a.paper_id != paper_id) {
            return Err(LocusError::Invalid(format!(
                "assessment {} belongs to paper {}, not {paper_id}",
                other.id, other.paper_id
            )));
        }
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        write_ai_suggestion(&tx, paper_id, suggestion, reason, primary_criterion_id)?;
        tx.execute(
            "DELETE FROM criterion_assessments WHERE paper_id = ?1",
            params![paper_id],
        )?;
        for assessment in assessments {
            write_assessment(&tx, assessment)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Apply what the AI changed about its own screening during chat: the criteria it
    /// reassessed and, if given, its new suggestion with reason and criterion. The other
    /// criteria, the analysis time and the reviewer's decision stay as they are.
    ///
    /// A `Primary` revision updates `criterion_assessments`, `papers`, and the primary row
    /// in `screening_runs` (when present). A `Secondary` revision updates ONLY the secondary
    /// row in `screening_runs` (keeping its `id` and `created_at`), returns `Err` when no
    /// secondary run exists, and never touches `papers` or `criterion_assessments`.
    pub fn revise_ai_screening(
        &self,
        paper_id: &str,
        slot: ScreenerSlot,
        assessments: &[CriterionAssessment],
        suggestion: Option<(Decision, &str, Option<&str>)>,
    ) -> Result<()> {
        if assessments.iter().any(|a| a.paper_id != paper_id) {
            return Err(LocusError::Invalid(format!(
                "an assessment does not belong to paper {paper_id}"
            )));
        }
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        match slot {
            ScreenerSlot::Primary => {
                for assessment in assessments {
                    write_assessment(&tx, assessment)?;
                }
                if let Some((decision, reason, criterion_id)) = suggestion {
                    let changed = tx.execute(
                        "UPDATE papers
                         SET ai_suggestion = ?1, ai_reason = ?2, ai_primary_criterion_id = ?3,
                             updated_at = ?4
                         WHERE id = ?5",
                        params![decision.as_str(), reason, criterion_id, now_ts(), paper_id],
                    )?;
                    require_found(changed, "paper", paper_id)?;
                }
                // The stored run feeds the comparison with a second screener, so it must agree.
                for mut run in read_screening_runs(&tx, paper_id)? {
                    if run.screener_slot != ScreenerSlot::Primary {
                        continue;
                    }
                    apply_run_revision(&mut run, assessments, suggestion);
                    write_screening_run(&tx, &run)?;
                }
            }
            ScreenerSlot::Secondary => {
                let mut secondary = read_screening_runs(&tx, paper_id)?
                    .into_iter()
                    .find(|run| run.screener_slot == ScreenerSlot::Secondary)
                    .ok_or_else(|| LocusError::NotFound {
                        entity: "screening_run",
                        id: format!("{paper_id}:secondary"),
                    })?;
                apply_run_revision(&mut secondary, assessments, suggestion);
                write_screening_run(&tx, &secondary)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Record the human reviewer's decision. Kept completely separate from `ai_suggestion`.
    pub fn set_user_decision(
        &self,
        paper_id: &str,
        decision: Option<Decision>,
        exclusion_criterion_id: Option<&str>,
        note: Option<&str>,
    ) -> Result<()> {
        self.update_paper_user_decision(
            paper_id,
            &ReviewerDecision {
                decision,
                exclusion_criterion_id: exclusion_criterion_id.map(String::from),
                note: note.map(String::from),
            },
        )?;
        Ok(())
    }

    /// Record the reviewer's decision and return the one it replaced. Passing the returned
    /// value back undoes the change, and that call returns the value to redo it with.
    ///
    /// An exclusion saved without a criterion is one on no specific criterion, which sets
    /// `exclusion_reason_cleared`. Anything else unsets it.
    pub fn update_paper_user_decision(
        &self,
        paper_id: &str,
        new: &ReviewerDecision,
    ) -> Result<ReviewerDecision> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let previous = tx
            .query_row(
                "SELECT user_decision, user_exclusion_criterion_id, user_note
                 FROM papers WHERE id = ?1",
                params![paper_id],
                |r| {
                    let decision: Option<String> = r.get(0)?;
                    Ok(ReviewerDecision {
                        decision: decision.as_deref().and_then(Decision::from_db),
                        exclusion_criterion_id: r.get(1)?,
                        note: r.get(2)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| LocusError::NotFound {
                entity: "paper",
                id: paper_id.to_string(),
            })?;
        let decision_changed = new.decision != previous.decision
            || new.exclusion_criterion_id != previous.exclusion_criterion_id;
        let decision_updated_at = decision_changed.then(now_iso);
        tx.execute(
            "UPDATE papers
             SET user_decision = ?1,
                 user_exclusion_criterion_id = ?2,
                 user_note = ?3,
                 updated_at = ?4,
                 exclusion_reason_cleared = ?6,
                 decision_updated_at = COALESCE(?7, decision_updated_at)
             WHERE id = ?5",
            params![
                new.decision.map(|d| d.as_str()),
                new.exclusion_criterion_id,
                new.note,
                now_ts(),
                paper_id,
                new.clears_exclusion_reason(),
                decision_updated_at,
            ],
        )?;
        tx.commit()?;
        Ok(previous)
    }

    /// Deletes the paper with its assessments, screening runs, chat and OCR text. The PDF stays
    /// on disk.
    pub fn delete_paper(&self, id: &str) -> Result<bool> {
        let changed = self
            .lock_conn()?
            .execute("DELETE FROM papers WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }

    // -------------------------------------------------------------------------
    // OCR pages
    // -------------------------------------------------------------------------

    /// Store the words recognized on one page, replacing any earlier result for that page.
    /// An empty `words` records that OCR ran and found no text.
    pub fn save_paper_ocr_page(
        &self,
        paper_id: &str,
        page_index: usize,
        words: &[StoredOcrWord],
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        write_ocr_page(&conn, paper_id, page_index, words)
    }

    /// Store `pages` in place of all earlier OCR pages for this paper. Either everything is
    /// saved or nothing is.
    pub fn save_paper_ocr_pages(
        &self,
        paper_id: &str,
        pages: &[(usize, Vec<StoredOcrWord>)],
    ) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM paper_ocr_pages WHERE paper_id = ?1",
            params![paper_id],
        )?;
        for (page_index, words) in pages {
            write_ocr_page(&tx, paper_id, *page_index, words)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The paper's stored OCR pages in page order. Pages that were never saved are absent.
    pub fn load_paper_ocr_pages(&self, paper_id: &str) -> Result<Vec<(usize, Vec<StoredOcrWord>)>> {
        read_ocr_pages(&*self.lock_conn()?, paper_id)
    }

    pub fn delete_paper_ocr_pages(&self, paper_id: &str) -> Result<()> {
        self.lock_conn()?.execute(
            "DELETE FROM paper_ocr_pages WHERE paper_id = ?1",
            params![paper_id],
        )?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Criterion Assessments
    // -------------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_assessment(
        &self,
        paper_id: &str,
        criterion_id: &str,
        verdict: CriterionVerdict,
        note: &str,
        citations: &[VerifiedCitation],
        verified: bool,
        unverified_reason: Option<&str>,
    ) -> Result<CriterionAssessment> {
        self.upsert_assessment_with_option(
            paper_id,
            criterion_id,
            verdict,
            None,
            note,
            citations,
            verified,
            unverified_reason,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_assessment_with_option(
        &self,
        paper_id: &str,
        criterion_id: &str,
        verdict: CriterionVerdict,
        matched_option: Option<&str>,
        note: &str,
        citations: &[VerifiedCitation],
        verified: bool,
        unverified_reason: Option<&str>,
    ) -> Result<CriterionAssessment> {
        let conn = self.lock_conn()?;
        write_assessment(
            &conn,
            &CriterionAssessment {
                id: Uuid::new_v4().to_string(),
                paper_id: paper_id.to_string(),
                criterion_id: criterion_id.to_string(),
                verdict,
                matched_option: non_blank(matched_option).map(String::from),
                note: note.to_string(),
                citations: citations.to_vec(),
                verified,
                unverified_reason: unverified_reason.map(String::from),
                unverified: !verified,
                verification_note: None,
                updated_at: now_ts(),
            },
        )?;

        conn.query_row(
            "SELECT id, paper_id, criterion_id, verdict, note, citations_json,
                    verified, unverified_reason, updated_at,
                    unverified, verification_note, matched_option
             FROM criterion_assessments
             WHERE paper_id = ?1 AND criterion_id = ?2",
            params![paper_id, criterion_id],
            map_assessment,
        )
        .map_err(LocusError::from)
    }

    pub fn list_assessments(&self, paper_id: &str) -> Result<Vec<CriterionAssessment>> {
        read_assessments(&*self.lock_conn()?, paper_id)
    }

    /// Set or clear the reviewer's note about an assessment's evidence. A new analysis of the
    /// criterion clears it.
    pub fn set_verification_note(
        &self,
        paper_id: &str,
        criterion_id: &str,
        note: Option<&str>,
    ) -> Result<()> {
        let changed = self.lock_conn()?.execute(
            "UPDATE criterion_assessments SET verification_note = ?1
             WHERE paper_id = ?2 AND criterion_id = ?3",
            params![note, paper_id, criterion_id],
        )?;
        require_found(changed, "criterion_assessment", criterion_id)
    }

    // -------------------------------------------------------------------------
    // Flags
    // -------------------------------------------------------------------------

    pub fn add_flag(
        &self,
        project_id: &str,
        name: &str,
        polarity: FlagPolarity,
        terms: &[String],
        enabled: bool,
    ) -> Result<Flag> {
        let flag = Flag {
            id: Uuid::new_v4().to_string(),
            project_id: project_id.to_string(),
            name: name.trim().to_string(),
            polarity,
            terms: terms.to_vec(),
            enabled,
        };
        self.upsert_flag(&flag)?;
        Ok(flag)
    }

    /// Insert the flag, or update the one with the same ID. A flag never changes project.
    pub fn upsert_flag(&self, flag: &Flag) -> Result<()> {
        write_flag(&*self.lock_conn()?, flag)
    }

    /// Add one enabled flag per keyword, and return the new flags with the number of keywords
    /// skipped. A keyword is skipped if the project already has a flag with that name or term,
    /// ignoring case, or if it repeats an earlier one. Blank keywords are ignored.
    pub fn add_keyword_flags(
        &self,
        project_id: &str,
        polarity: FlagPolarity,
        keywords: &[String],
    ) -> Result<(Vec<Flag>, usize)> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut taken: HashSet<String> = read_flags(&tx, project_id)?
            .into_iter()
            .flat_map(|flag| flag.terms.into_iter().chain([flag.name]))
            .map(|term| term.trim().to_lowercase())
            .collect();
        let mut added = Vec::new();
        let mut skipped = 0;
        for keyword in keywords.iter().map(|k| k.trim()).filter(|k| !k.is_empty()) {
            if !taken.insert(keyword.to_lowercase()) {
                skipped += 1;
                continue;
            }
            let flag = Flag {
                id: Uuid::new_v4().to_string(),
                project_id: project_id.to_string(),
                name: keyword.to_string(),
                polarity,
                terms: vec![keyword.to_string()],
                enabled: true,
            };
            write_flag(&tx, &flag)?;
            added.push(flag);
        }
        tx.commit()?;
        Ok((added, skipped))
    }

    /// Give all the flags one polarity. If any ID is unknown, nothing changes.
    pub fn move_flags_polarity(&self, flag_ids: &[String], polarity: FlagPolarity) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        for id in flag_ids {
            let changed = tx.execute(
                "UPDATE flags SET polarity = ?1 WHERE id = ?2",
                params![polarity.as_str(), id],
            )?;
            require_found(changed, "flag", id)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Undo a bucket clear with one transaction so the reader only needs one rescan.
    pub fn restore_flags(&self, flags: &[Flag]) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        for flag in flags {
            write_flag(&tx, flag)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Delete all the flags together. IDs already gone are ignored.
    pub fn delete_flags(&self, flag_ids: &[String]) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        for id in flag_ids {
            tx.execute("DELETE FROM flags WHERE id = ?1", params![id])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_flag(&self, id: &str) -> Result<bool> {
        let changed = self
            .lock_conn()?
            .execute("DELETE FROM flags WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }

    pub fn list_flags(&self, project_id: &str) -> Result<Vec<Flag>> {
        read_flags(&*self.lock_conn()?, project_id)
    }

    // -------------------------------------------------------------------------
    // Follow-up Chat (persisted per paper)
    // -------------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    pub fn add_chat_message(
        &self,
        paper_id: &str,
        role: ChatRole,
        content: &str,
        citations: &[VerifiedCitation],
        decision_proposal: Option<&DecisionChangeProposal>,
        provider: Option<&str>,
        model: Option<&str>,
    ) -> Result<ChatMessage> {
        let msg = ChatMessage {
            id: Uuid::new_v4().to_string(),
            paper_id: paper_id.to_string(),
            role,
            content: content.to_string(),
            citations: citations.to_vec(),
            decision_proposal: decision_proposal.cloned(),
            provider: provider.map(String::from),
            model: model.map(String::from),
            created_at: now_ts(),
        };
        self.save_chat_message(&msg)?;
        Ok(msg)
    }

    /// Insert the message, or update the one with the same ID, so a streamed reply can be saved
    /// repeatedly while it grows.
    pub fn save_chat_message(&self, msg: &ChatMessage) -> Result<()> {
        write_chat_message(&*self.lock_conn()?, msg)
    }

    pub fn list_chat_messages(&self, paper_id: &str) -> Result<Vec<ChatMessage>> {
        read_chat_messages(&*self.lock_conn()?, paper_id)
    }

    /// Update the acceptance/rejection status of a chat message's proposed decision change.
    /// This changes only the proposal. To apply an accepted one, call `set_ai_suggestion` or
    /// `update_paper_user_decision`.
    pub fn resolve_chat_proposal(
        &self,
        message_id: &str,
        status: ProposalStatus,
    ) -> Result<ChatMessage> {
        let conn = self.lock_conn()?;
        let mut msg: ChatMessage = conn
            .query_row(
                "SELECT id, paper_id, role, content, citations_json,
                        decision_proposal_json, provider, model, created_at
                 FROM chat_messages WHERE id = ?1",
                params![message_id],
                map_chat_message,
            )
            .optional()?
            .ok_or_else(|| LocusError::NotFound {
                entity: "chat_message",
                id: message_id.to_string(),
            })?;

        let Some(ref mut proposal) = msg.decision_proposal else {
            return Err(LocusError::Invalid(
                "chat message does not have a decision change proposal".into(),
            ));
        };
        proposal.status = status;
        let updated_json = serde_json::to_string(proposal)?;
        conn.execute(
            "UPDATE chat_messages SET decision_proposal_json = ?1 WHERE id = ?2",
            params![updated_json, message_id],
        )?;
        Ok(msg)
    }

    /// Same as `resolve_chat_proposal`.
    pub fn update_chat_proposal_status(
        &self,
        message_id: &str,
        status: ProposalStatus,
    ) -> Result<ChatMessage> {
        self.resolve_chat_proposal(message_id, status)
    }

    // -------------------------------------------------------------------------
    // UI Preferences (persisted across launches)
    // -------------------------------------------------------------------------

    pub fn set_pref(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO app_prefs (key, value, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value, now_ts()],
        )?;
        Ok(())
    }

    pub fn get_pref(&self, key: &str) -> Result<Option<String>> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT value FROM app_prefs WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()
        .map_err(LocusError::from)
    }
}

pub(crate) fn now_ts() -> i64 {
    Utc::now().timestamp_millis()
}

pub(crate) fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn map_open_error(err: rusqlite::Error) -> LocusError {
    let locus_err = LocusError::from(err);
    if crate::error::is_corrupt_db_error(&locus_err) {
        LocusError::CorruptDatabase(locus_err.to_string())
    } else {
        locus_err
    }
}

fn run_quick_check(conn: &Connection) -> Result<()> {
    let mut stmt = conn
        .prepare("PRAGMA quick_check")
        .map_err(map_open_error)?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(map_open_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(map_open_error)?;
    if rows.len() == 1 && rows[0].eq_ignore_ascii_case("ok") {
        Ok(())
    } else {
        Err(LocusError::CorruptDatabase(rows.join("; ")))
    }
}

fn create_pre_migration_backup(
    conn: &Connection,
    db_path: &Path,
    old_version: i64,
) -> Result<PathBuf> {
    let parent = match db_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let dir = parent.join("backups");
    std::fs::create_dir_all(&dir)?;
    let ts = Utc::now().format("%Y%m%dT%H%M%S%3fZ");
    let filename = format!("locus-pre-migration-v{old_version}-{ts}.db");
    let dest = dir.join(&filename);
    let tmp = dir.join(format!(".{filename}.tmp"));
    if tmp.exists() {
        let _ = std::fs::remove_file(&tmp);
    }
    let tmp_str = tmp
        .to_str()
        .ok_or_else(|| LocusError::Invalid("backup path is not valid UTF-8".into()))?;
    if let Err(err) = conn.execute("VACUUM INTO ?1", params![tmp_str]) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    if let Err(err) = std::fs::rename(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.into());
    }
    let _ = prune_backup_family(&dir, is_pre_migration_backup, MAX_PRE_MIGRATION_BACKUPS);
    Ok(dest)
}

/// List `locus-*.db` backups in `db_dir/backups` (or `db_dir` itself if it is already a
/// `backups` directory), sorted newest first by modification time (falling back to filename
/// descending on ties).
pub fn list_backups(db_dir: &Path) -> Result<Vec<PathBuf>> {
    let backups_dir = if db_dir.join("backups").is_dir() {
        db_dir.join("backups")
    } else if db_dir.file_name().is_some_and(|n| n == "backups") && db_dir.is_dir() {
        db_dir.to_path_buf()
    } else {
        return Ok(Vec::new());
    };
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in std::fs::read_dir(&backups_dir)? {
        let path = entry?.path();
        if is_backup_file(&path) {
            files.push(path);
        }
    }
    sort_backups_newest_first(&mut files);
    Ok(files)
}

/// Validate `backup_path` with `PRAGMA quick_check`, move any existing database and `-wal`/`-shm`
/// sidecars to a timestamped `.replaced-<YYYYMMDD-HHMMSS>` safety copy, and atomically restore
/// `backup_path` over `db_path`.
pub fn restore_backup(backup_path: &Path, db_path: &Path) -> Result<()> {
    if !backup_path.is_file() {
        return Err(LocusError::Invalid(format!(
            "backup file does not exist: {}",
            backup_path.display()
        )));
    }
    let check_conn = Connection::open_with_flags(
        backup_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(map_open_error)?;
    run_quick_check(&check_conn)?;
    drop(check_conn);

    if let Some(parent) = db_path.parent()
        && !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    let file_name = db_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("locus.db");
    let parent = match db_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let tmp = parent.join(format!(".{file_name}.restore-{}.tmp", Uuid::new_v4()));
    if let Err(err) = std::fs::copy(backup_path, &tmp) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }

    let ts = Utc::now().format("%Y%m%d-%H%M%S");
    let mut safety_base = parent.join(format!("{file_name}.replaced-{ts}"));
    if safety_base.exists()
        || PathBuf::from(format!("{}-wal", safety_base.display())).exists()
        || PathBuf::from(format!("{}-shm", safety_base.display())).exists()
    {
        let short = &Uuid::new_v4().simple().to_string()[..8];
        safety_base = parent.join(format!("{file_name}.replaced-{ts}-{short}"));
    }

    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for suffix in ["", "-wal", "-shm"] {
        let orig = if suffix.is_empty() {
            db_path.to_path_buf()
        } else {
            PathBuf::from(format!("{}{suffix}", db_path.display()))
        };
        if orig.exists() {
            let dest = if suffix.is_empty() {
                safety_base.clone()
            } else {
                PathBuf::from(format!("{}{suffix}", safety_base.display()))
            };
            if let Err(err) = std::fs::rename(&orig, &dest) {
                for (prev_orig, prev_dest) in moved.into_iter().rev() {
                    let _ = std::fs::rename(prev_dest, prev_orig);
                }
                let _ = std::fs::remove_file(&tmp);
                return Err(err.into());
            }
            moved.push((orig, dest));
        }
    }

    if let Err(err) = std::fs::rename(&tmp, db_path) {
        let _ = std::fs::remove_file(&tmp);
        for (prev_orig, prev_dest) in moved.into_iter().rev() {
            let _ = std::fs::rename(prev_dest, prev_orig);
        }
        return Err(err.into());
    }
    Ok(())
}

fn sort_backups_newest_first(files: &mut [PathBuf]) {
    files.sort_by(|a, b| {
        let mod_a = std::fs::metadata(a).and_then(|m| m.modified()).ok();
        let mod_b = std::fs::metadata(b).and_then(|m| m.modified()).ok();
        mod_b
            .cmp(&mod_a)
            .then_with(|| b.file_name().cmp(&a.file_name()))
    });
}

fn is_backup_file(path: &Path) -> bool {
    path.is_file()
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| name.starts_with("locus-") && name.ends_with(".db"))
}

fn is_pre_migration_backup(path: &Path) -> bool {
    path.is_file()
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| name.starts_with("locus-pre-migration-") && name.ends_with(".db"))
}

fn is_daily_backup(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let Some(date) = name
        .strip_prefix("locus-")
        .and_then(|s| s.strip_suffix(".db"))
    else {
        return false;
    };
    let bytes = date.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
}

fn prune_backup_family(
    dir: &Path,
    predicate: fn(&Path) -> bool,
    max_keep: usize,
) -> Result<usize> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if predicate(&path) {
            files.push(path);
        }
    }
    sort_backups_newest_first(&mut files);
    let mut pruned = 0usize;
    for old in files.into_iter().skip(max_keep) {
        std::fs::remove_file(old)?;
        pruned += 1;
    }
    Ok(pruned)
}

fn prune_old_backups(dir: &Path, max_daily_keep: usize) -> Result<usize> {
    let daily_pruned = prune_backup_family(dir, is_daily_backup, max_daily_keep)?;
    let pre_mig_pruned =
        prune_backup_family(dir, is_pre_migration_backup, MAX_PRE_MIGRATION_BACKUPS)?;
    Ok(daily_pruned + pre_mig_pruned)
}

const PROJECT_COLUMNS: &str =
    "id, name, protocol_text, created_at, updated_at, symbol, covidence_url, folder_path, hide_ai_until_decided";

const PAPER_COLUMNS: &str = "id, project_id, title, file_path, page_count, status,
    ai_suggestion, ai_reason, ai_primary_criterion_id,
    user_decision, user_exclusion_criterion_id, user_note,
    error_message, last_analyzed_at, created_at, updated_at,
    settled, pinned, authors_year, full_title, exclusion_reason_cleared, position, authors, journal, published_date, original_file_name, doi, covidence_id, abstract_text, decision_updated_at";

fn non_blank(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

/// An unscreened paper with a fresh ID, not yet saved.
pub(crate) fn new_paper(project_id: &str, title: &str, file_path: &str, page_count: u32) -> Paper {
    let now = now_ts();
    Paper {
        id: Uuid::new_v4().to_string(),
        project_id: project_id.to_string(),
        title: title.trim().to_string(),
        file_path: file_path.to_string(),
        page_count,
        status: PaperStatus::Unscreened,
        ai_suggestion: None,
        ai_reason: None,
        ai_primary_criterion_id: None,
        user_decision: None,
        user_exclusion_criterion_id: None,
        user_note: None,
        error_message: None,
        last_analyzed_at: None,
        created_at: now,
        updated_at: now,
        settled: false,
        pinned: false,
        authors_year: None,
        original_file_name: None,
        doi: None,
        covidence_id: None,
        abstract_text: None,
        decision_updated_at: None,
        authors: None,
        journal: None,
        published_date: None,
        full_title: None,
        exclusion_reason_cleared: false,
        position: 0,
    }
}

/// The position that puts a paper at the end of its project's list.
pub(crate) fn next_position(conn: &Connection, project_id: &str) -> Result<i32> {
    conn.query_row(
        "SELECT COALESCE(MAX(position) + 1, 0) FROM papers WHERE project_id = ?1",
        params![project_id],
        |r| r.get(0),
    )
    .map_err(LocusError::from)
}

pub(crate) fn write_paper(conn: &Connection, paper: &Paper) -> Result<()> {
    conn.execute(
        &format!(
            "INSERT INTO papers ({PAPER_COLUMNS}) VALUES
             (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11,
              ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30)"
        ),
        params![
            paper.id,
            paper.project_id,
            paper.title,
            paper.file_path,
            paper.page_count,
            paper.status.as_str(),
            paper.ai_suggestion.map(|d| d.as_str()),
            paper.ai_reason,
            paper.ai_primary_criterion_id,
            paper.user_decision.map(|d| d.as_str()),
            paper.user_exclusion_criterion_id,
            paper.user_note,
            paper.error_message,
            paper.last_analyzed_at,
            paper.created_at,
            paper.updated_at,
            paper.settled,
            paper.pinned,
            paper.authors_year,
            paper.full_title,
            paper.exclusion_reason_cleared,
            paper.position,
            paper.authors,
            paper.journal,
            paper.published_date,
            paper.original_file_name,
            paper.doi,
            paper.covidence_id,
            paper.abstract_text,
            paper.decision_updated_at,
        ],
    )?;
    Ok(())
}

pub(crate) fn read_paper(conn: &Connection, paper_id: &str) -> Result<Option<Paper>> {
    conn.query_row(
        &format!("SELECT {PAPER_COLUMNS} FROM papers WHERE id = ?1"),
        params![paper_id],
        map_paper,
    )
    .optional()
    .map_err(LocusError::from)
}

pub(crate) fn require_paper(conn: &Connection, paper_id: &str) -> Result<Paper> {
    read_paper(conn, paper_id)?.ok_or_else(|| LocusError::NotFound {
        entity: "paper",
        id: paper_id.to_string(),
    })
}

pub(crate) fn read_papers(conn: &Connection, project_id: &str) -> Result<Vec<Paper>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {PAPER_COLUMNS} FROM papers WHERE project_id = ?1
         ORDER BY position ASC, created_at ASC, rowid ASC"
    ))?;
    let rows = stmt.query_map(params![project_id], map_paper)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(LocusError::from)
}

pub(crate) fn read_assessments(
    conn: &Connection,
    paper_id: &str,
) -> Result<Vec<CriterionAssessment>> {
    let mut stmt = conn.prepare(
        "SELECT id, paper_id, criterion_id, verdict, note, citations_json,
                verified, unverified_reason, updated_at,
                unverified, verification_note, matched_option
         FROM criterion_assessments WHERE paper_id = ?1 ORDER BY rowid ASC",
    )?;
    let rows = stmt.query_map(params![paper_id], map_assessment)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(LocusError::from)
}

pub(crate) fn read_chat_messages(conn: &Connection, paper_id: &str) -> Result<Vec<ChatMessage>> {
    let mut stmt = conn.prepare(
        "SELECT id, paper_id, role, content, citations_json,
                decision_proposal_json, provider, model, created_at
         FROM chat_messages WHERE paper_id = ?1 ORDER BY created_at ASC, rowid ASC",
    )?;
    let rows = stmt.query_map(params![paper_id], map_chat_message)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(LocusError::from)
}

pub(crate) fn write_chat_message(conn: &Connection, msg: &ChatMessage) -> Result<()> {
    let proposal_json = msg
        .decision_proposal
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    conn.execute(
        "INSERT INTO chat_messages (
            id, paper_id, role, content, citations_json,
            decision_proposal_json, provider, model, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(id) DO UPDATE SET
            content = excluded.content,
            citations_json = excluded.citations_json,
            decision_proposal_json = excluded.decision_proposal_json,
            provider = excluded.provider,
            model = excluded.model",
        params![
            msg.id,
            msg.paper_id,
            msg.role.as_str(),
            msg.content,
            serde_json::to_string(&msg.citations)?,
            proposal_json,
            msg.provider,
            msg.model,
            msg.created_at,
        ],
    )?;
    Ok(())
}

fn write_flag(conn: &Connection, flag: &Flag) -> Result<()> {
    conn.execute(
        "INSERT INTO flags (id, project_id, name, polarity, terms_json, enabled)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            polarity = excluded.polarity,
            terms_json = excluded.terms_json,
            enabled = excluded.enabled",
        params![
            flag.id,
            flag.project_id,
            flag.name,
            flag.polarity.as_str(),
            serde_json::to_string(&flag.terms)?,
            i32::from(flag.enabled),
        ],
    )?;
    Ok(())
}

fn read_flags(conn: &Connection, project_id: &str) -> Result<Vec<Flag>> {
    let mut stmt = conn.prepare(
        "SELECT id, project_id, name, polarity, terms_json, enabled
         FROM flags WHERE project_id = ?1 ORDER BY rowid ASC",
    )?;
    let rows = stmt.query_map(params![project_id], map_flag)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(LocusError::from)
}

pub(crate) fn read_ocr_pages(
    conn: &Connection,
    paper_id: &str,
) -> Result<Vec<(usize, Vec<StoredOcrWord>)>> {
    let mut stmt = conn.prepare(
        "SELECT page_index, words_json FROM paper_ocr_pages
         WHERE paper_id = ?1 ORDER BY page_index ASC",
    )?;
    let rows = stmt.query_map(params![paper_id], map_ocr_page)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(LocusError::from)
}

pub(crate) fn require_found(changed: usize, entity: &'static str, id: &str) -> Result<()> {
    if changed == 0 {
        return Err(LocusError::NotFound {
            entity,
            id: id.to_string(),
        });
    }
    Ok(())
}

pub(crate) fn invalid_column(
    index: usize,
    error: impl Into<Box<dyn std::error::Error + Send + Sync>>,
) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(index, Type::Text, error.into())
}

fn write_ai_suggestion(
    conn: &Connection,
    paper_id: &str,
    suggestion: Decision,
    reason: &str,
    primary_criterion_id: Option<&str>,
) -> Result<()> {
    let changed = conn.execute(
        "UPDATE papers
         SET status = 'ready',
             ai_suggestion = ?1,
             ai_reason = ?2,
             ai_primary_criterion_id = ?3,
             error_message = NULL,
             last_analyzed_at = ?4,
             updated_at = ?4
         WHERE id = ?5",
        params![
            suggestion.as_str(),
            reason,
            primary_criterion_id,
            now_ts(),
            paper_id,
        ],
    )?;
    require_found(changed, "paper", paper_id)
}

fn apply_run_revision(
    run: &mut ScreeningRun,
    assessments: &[CriterionAssessment],
    suggestion: Option<(Decision, &str, Option<&str>)>,
) {
    for new in assessments {
        run.assessments
            .retain(|a| a.criterion_id != new.criterion_id);
        run.assessments.push(new.clone());
    }
    if let Some((decision, reason, criterion_id)) = suggestion {
        run.suggested_decision = decision;
        run.reason = reason.to_string();
        run.primary_criterion_id = criterion_id.map(String::from);
    }
}

pub(crate) fn write_assessment(conn: &Connection, a: &CriterionAssessment) -> Result<()> {
    conn.execute(
        "INSERT INTO criterion_assessments (
            id, paper_id, criterion_id, verdict, note, citations_json,
            verified, unverified_reason, verification_note, matched_option, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(paper_id, criterion_id) DO UPDATE SET
            verdict = excluded.verdict,
            note = excluded.note,
            citations_json = excluded.citations_json,
            verified = excluded.verified,
            unverified_reason = excluded.unverified_reason,
            verification_note = excluded.verification_note,
            matched_option = excluded.matched_option,
            updated_at = excluded.updated_at",
        params![
            a.id,
            a.paper_id,
            a.criterion_id,
            a.verdict.as_str(),
            a.note,
            serde_json::to_string(&a.citations)?,
            i32::from(a.verified),
            a.unverified_reason,
            a.verification_note,
            a.matched_option,
            a.updated_at,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_ocr_page(
    conn: &Connection,
    paper_id: &str,
    page_index: usize,
    words: &[StoredOcrWord],
) -> Result<()> {
    // JSON turns NaN and infinity into null, which would make the page unreadable later.
    if let Some(word) = words
        .iter()
        .find(|w| ![w.x, w.y, w.w, w.h].iter().all(|v| v.is_finite()))
    {
        return Err(LocusError::Invalid(format!(
            "OCR word {:?} on page index {page_index} has a non-finite box",
            word.text
        )));
    }
    conn.execute(
        "INSERT INTO paper_ocr_pages (paper_id, page_index, words_json, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(paper_id, page_index) DO UPDATE SET
            words_json = excluded.words_json,
            updated_at = excluded.updated_at",
        params![
            paper_id,
            page_index,
            serde_json::to_string(words)?,
            now_ts()
        ],
    )?;
    Ok(())
}

fn map_ocr_page(row: &Row<'_>) -> rusqlite::Result<(usize, Vec<StoredOcrWord>)> {
    let words_json: String = row.get(1)?;
    let words = serde_json::from_str(&words_json).map_err(|e| invalid_column(1, e))?;
    Ok((row.get(0)?, words))
}

fn map_project(row: &Row<'_>) -> rusqlite::Result<Project> {
    let hide_ai: i32 = row.get(8)?;
    Ok(Project {
        id: row.get(0)?,
        name: row.get(1)?,
        protocol_text: row.get(2)?,
        created_at: row.get(3)?,
        updated_at: row.get(4)?,
        symbol: row.get(5)?,
        covidence_url: row.get(6)?,
        folder_path: row.get(7)?,
        hide_ai_until_decided: hide_ai != 0,
    })
}

fn map_criterion(row: &Row<'_>) -> rusqlite::Result<Criterion> {
    let kind_str: String = row.get(5)?;
    let approved_i: i32 = row.get(6)?;
    let options_json: String = row.get(7)?;
    let options: Vec<String> = serde_json::from_str(&options_json).unwrap_or_default();
    Ok(Criterion {
        id: row.get(0)?,
        project_id: row.get(1)?,
        position: row.get(2)?,
        title: row.get(3)?,
        description: row.get(4)?,
        kind: CriterionKind::from_db(&kind_str),
        options,
        approved: approved_i != 0,
    })
}

fn map_paper(row: &Row<'_>) -> rusqlite::Result<Paper> {
    let status_str: String = row.get(5)?;
    let ai_str: Option<String> = row.get(6)?;
    let user_str: Option<String> = row.get(9)?;
    Ok(Paper {
        id: row.get(0)?,
        project_id: row.get(1)?,
        title: row.get(2)?,
        file_path: row.get(3)?,
        page_count: row.get(4)?,
        status: PaperStatus::from_db(&status_str),
        ai_suggestion: ai_str.as_deref().and_then(Decision::from_db),
        ai_reason: row.get(7)?,
        ai_primary_criterion_id: row.get(8)?,
        user_decision: user_str.as_deref().and_then(Decision::from_db),
        user_exclusion_criterion_id: row.get(10)?,
        user_note: row.get(11)?,
        error_message: row.get(12)?,
        last_analyzed_at: row.get(13)?,
        created_at: row.get(14)?,
        updated_at: row.get(15)?,
        settled: row.get(16)?,
        pinned: row.get(17)?,
        authors_year: row.get(18)?,
        full_title: row.get(19)?,
        exclusion_reason_cleared: row.get(20)?,
        position: row.get(21)?,
        authors: row.get(22)?,
        journal: row.get(23)?,
        published_date: row.get(24)?,
        original_file_name: row.get(25)?,
        doi: row.get(26)?,
        covidence_id: row.get(27)?,
        abstract_text: row.get(28)?,
        decision_updated_at: row.get(29)?,
    })
}

fn map_assessment(row: &Row<'_>) -> rusqlite::Result<CriterionAssessment> {
    let verdict_str: String = row.get(3)?;
    let citations_json: String = row.get(5)?;
    let verified_i: i32 = row.get(6)?;
    let citations: Vec<VerifiedCitation> =
        serde_json::from_str(&citations_json).unwrap_or_default();
    Ok(CriterionAssessment {
        id: row.get(0)?,
        paper_id: row.get(1)?,
        criterion_id: row.get(2)?,
        verdict: CriterionVerdict::from_db(&verdict_str).unwrap_or(CriterionVerdict::Unclear),
        matched_option: row.get(11)?,
        note: row.get(4)?,
        citations,
        verified: verified_i != 0,
        unverified_reason: row.get(7)?,
        updated_at: row.get(8)?,
        unverified: row.get(9)?,
        verification_note: row.get(10)?,
    })
}

fn map_flag(row: &Row<'_>) -> rusqlite::Result<Flag> {
    let polarity_str: String = row.get(3)?;
    let terms_json: String = row.get(4)?;
    let enabled_i: i32 = row.get(5)?;
    let terms: Vec<String> = serde_json::from_str(&terms_json).unwrap_or_default();
    Ok(Flag {
        id: row.get(0)?,
        project_id: row.get(1)?,
        name: row.get(2)?,
        polarity: FlagPolarity::from_db(&polarity_str),
        terms,
        enabled: enabled_i != 0,
    })
}

fn map_chat_message(row: &Row<'_>) -> rusqlite::Result<ChatMessage> {
    let role_str: String = row.get(2)?;
    let citations_json: String = row.get(4)?;
    let proposal_json: Option<String> = row.get(5)?;
    let citations: Vec<VerifiedCitation> =
        serde_json::from_str(&citations_json).unwrap_or_default();
    let decision_proposal = proposal_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok());
    Ok(ChatMessage {
        id: row.get(0)?,
        paper_id: row.get(1)?,
        role: ChatRole::from_db(&role_str),
        content: row.get(3)?,
        citations,
        decision_proposal,
        provider: row.get(6)?,
        model: row.get(7)?,
        created_at: row.get(8)?,
    })
}

impl LocusStore {
    /// Append new criteria without replacing existing IDs or cascading assessment deletions.
    pub fn import_criteria(
        &self,
        project_id: &str,
        rows: Vec<crate::transfer::SharedCriterion>,
    ) -> Result<Vec<Criterion>> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing = tx.prepare("SELECT id, project_id, position, title, description, kind, approved, options_json FROM criteria WHERE project_id = ?1")?
            .query_map([project_id], map_criterion)?.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut next = existing.iter().map(|c| c.position).max().unwrap_or(-1) + 1;
        let mut added = Vec::new();
        for row in rows {
            let title = row.title.trim().to_owned();
            let description = row.description.trim().to_owned();
            let options = normalize_criterion_options(&row.options);
            if title.is_empty() || (row.kind == CriterionKind::OneOf && options.is_empty()) {
                return Err(LocusError::Invalid(
                    "Check the criterion names and options.".into(),
                ));
            }
            if existing.iter().chain(&added).any(|c| {
                c.title.eq_ignore_ascii_case(&title)
                    && c.description == description
                    && c.kind == row.kind
                    && c.options == options
            }) {
                continue;
            }
            let id = Uuid::new_v4().to_string();
            tx.execute("INSERT INTO criteria (id, project_id, position, title, description, kind, options_json, approved)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",params![id,project_id,next,title,description,row.kind.as_str(),serde_json::to_string(&options)?,row.approved])?;
            added.push(Criterion {
                id,
                project_id: project_id.into(),
                position: next,
                title,
                description,
                kind: row.kind,
                options,
                approved: row.approved,
            });
            next += 1;
        }
        tx.commit()?;
        Ok(added)
    }

    pub fn import_flags(
        &self,
        project_id: &str,
        set: crate::transfer::FlagSet,
    ) -> Result<Vec<Flag>> {
        use crate::transfer::SharedFlag;
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut taken: HashSet<_> = read_flags(&tx, project_id)?
            .into_iter()
            .flat_map(|f| f.terms.into_iter().chain([f.name]))
            .map(|t| t.trim().to_lowercase())
            .collect();
        let mut added = vec![];
        for (polarity, bucket) in [
            (FlagPolarity::Positive, set.include),
            (FlagPolarity::Negative, set.exclude),
            (FlagPolarity::Neutral, set.neutral),
        ] {
            for item in bucket {
                let (name, terms, enabled) = match item {
                    SharedFlag::Keyword(s) => (s.clone(), vec![s], true),
                    SharedFlag::Group {
                        name,
                        terms,
                        enabled,
                    } => (name, terms, enabled),
                };
                let name = name.trim().to_owned();
                if name.is_empty() || terms.is_empty() || terms.iter().any(|s| s.trim().is_empty())
                {
                    return Err(LocusError::Invalid(
                        "A flag is missing its name or keywords.".into(),
                    ));
                }
                if taken.contains(&name.to_lowercase()) {
                    continue;
                }
                let terms: Vec<_> = terms
                    .iter()
                    .map(|s| s.trim().to_owned())
                    .filter(|s| taken.insert(s.to_lowercase()))
                    .collect();
                if terms.is_empty() {
                    continue;
                }
                taken.insert(name.to_lowercase());
                let flag = Flag {
                    id: Uuid::new_v4().to_string(),
                    project_id: project_id.into(),
                    name,
                    polarity,
                    terms,
                    enabled,
                };
                write_flag(&tx, &flag)?;
                added.push(flag);
            }
        }
        tx.commit()?;
        Ok(added)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use locus_pdf::NormRect;

    #[test]
    fn a_project_folder_path_round_trips() {
        let store = LocusStore::open_in_memory().unwrap();
        let project = store.create_project("Review", "").unwrap();
        assert_eq!(project.folder_path, None);
        let saved = |store: &LocusStore| store.get_project(&project.id).unwrap().unwrap();
        store
            .set_project_folder_path(&project.id, Some("/tmp/Locus/Review "))
            .unwrap();
        assert_eq!(
            saved(&store).folder_path.as_deref(),
            Some("/tmp/Locus/Review ")
        );
        assert_eq!(store.list_projects().unwrap()[0], saved(&store));
        store.set_project_folder_path(&project.id, None).unwrap();
        assert_eq!(saved(&store).folder_path, None);
        assert!(store.set_project_folder_path("missing", None).is_err());
    }

    #[test]
    fn ai_revision_leaves_the_reviewer_decision_and_other_criteria() {
        let store = LocusStore::open_in_memory().unwrap();
        let project = store.create_project("Review", "").unwrap();
        let rule = |title: &str| (title.into(), "".into(), CriterionKind::Inclusion, true);
        let criteria = store
            .replace_criteria(&project.id, &[rule("Children"), rule("Randomized")])
            .unwrap();
        let added = store
            .add_paper(&project.id, "Smith 2024", "/tmp/smith.pdf", 2)
            .unwrap();
        store
            .set_ai_suggestion(&added.id, Decision::Exclude, "Adults", None)
            .unwrap();
        for c in &criteria {
            let verdict = CriterionVerdict::NotMet;
            store
                .upsert_assessment(&added.id, &c.id, verdict, "Old", &[], true, None)
                .unwrap();
        }
        let paper = store.get_paper(&added.id).unwrap().unwrap();
        store
            .set_user_decision(&paper.id, Some(Decision::Exclude), None, Some("mine"))
            .unwrap();
        let before = store.list_assessments(&paper.id).unwrap();
        let mut revised = before[0].clone();
        revised.note = "Revised after discussion".into();

        store
            .revise_ai_screening(
                &paper.id,
                ScreenerSlot::Primary,
                std::slice::from_ref(&revised),
                Some((Decision::Include, "Subgroup reported", None)),
            )
            .unwrap();

        let after = store.get_paper(&paper.id).unwrap().unwrap();
        assert_eq!(after.ai_suggestion, Some(Decision::Include));
        assert_eq!(after.user_decision, Some(Decision::Exclude));
        assert_eq!(after.user_note.as_deref(), Some("mine"));
        assert_eq!(after.last_analyzed_at, paper.last_analyzed_at);
        let assessments = store.list_assessments(&paper.id).unwrap();
        assert_eq!(assessments.len(), before.len());
        assert!(assessments.iter().any(|a| a.note == revised.note));
    }

    #[test]
    fn secondary_revision_leaves_papers_assessments_and_primary_run_untouched() {
        let store = LocusStore::open_in_memory().unwrap();
        let project = store.create_project("Review", "").unwrap();
        let rule = |title: &str| (title.into(), "".into(), CriterionKind::Inclusion, true);
        let criteria = store
            .replace_criteria(&project.id, &[rule("Children"), rule("Randomized")])
            .unwrap();
        let added = store
            .add_paper(&project.id, "Mendez 2024", "/tmp/mendez.pdf", 4)
            .unwrap();
        store
            .set_ai_suggestion(&added.id, Decision::Exclude, "Primary reason", Some(&criteria[0].id))
            .unwrap();
        for c in &criteria {
            store
                .upsert_assessment(&added.id, &c.id, CriterionVerdict::NotMet, "Primary note", &[], true, None)
                .unwrap();
        }
        let primary_assessments = store.list_assessments(&added.id).unwrap();
        let primary_run = ScreeningRun {
            id: "run-primary".into(),
            paper_id: added.id.clone(),
            screener_slot: ScreenerSlot::Primary,
            provider: "claude".into(),
            model: "claude-sonnet-5-6".into(),
            suggested_decision: Decision::Exclude,
            reason: "Primary reason".into(),
            primary_criterion_id: Some(criteria[0].id.clone()),
            assessments: primary_assessments.clone(),
            input_tokens: 100,
            output_tokens: 20,
            cost_usd: None,
            duration_ms: 500,
            created_at: 1000,
        };
        store.save_screening_run(&primary_run).unwrap();

        let paper_before = store.get_paper(&added.id).unwrap().unwrap();
        let assessments_before = store.list_assessments(&added.id).unwrap();

        // Missing secondary run returns Err.
        let mut revised = CriterionAssessment::new(
            &added.id,
            &criteria[0].id,
            CriterionVerdict::Met,
            "Secondary revised note",
            vec![],
            None,
        );
        revised.id = "rev-1".into();
        let err = store.revise_ai_screening(
            &added.id,
            ScreenerSlot::Secondary,
            std::slice::from_ref(&revised),
            Some((Decision::Include, "Secondary revised reason", None)),
        );
        assert!(err.is_err());

        // Save a secondary run, then revise it.
        let secondary_assessments = vec![
            CriterionAssessment::new(
                &added.id,
                &criteria[0].id,
                CriterionVerdict::Unclear,
                "Secondary original 1",
                vec![],
                None,
            ),
            CriterionAssessment::new(
                &added.id,
                &criteria[1].id,
                CriterionVerdict::Met,
                "Secondary original 2",
                vec![],
                None,
            ),
        ];
        let secondary_run = ScreeningRun {
            id: "run-secondary".into(),
            paper_id: added.id.clone(),
            screener_slot: ScreenerSlot::Secondary,
            provider: "antigravity".into(),
            model: "gemini-helium".into(),
            suggested_decision: Decision::Unsure,
            reason: "Secondary original reason".into(),
            primary_criterion_id: Some(criteria[0].id.clone()),
            assessments: secondary_assessments,
            input_tokens: 80,
            output_tokens: 15,
            cost_usd: None,
            duration_ms: 400,
            created_at: 2000,
        };
        store.save_screening_run(&secondary_run).unwrap();

        store
            .revise_ai_screening(
                &added.id,
                ScreenerSlot::Secondary,
                std::slice::from_ref(&revised),
                Some((Decision::Include, "Secondary revised reason", None)),
            )
            .unwrap();

        // Papers, criterion_assessments, and Primary run are completely unchanged.
        let paper_after = store.get_paper(&added.id).unwrap().unwrap();
        let assessments_after = store.list_assessments(&added.id).unwrap();
        assert_eq!(paper_after, paper_before);
        assert_eq!(assessments_after, assessments_before);

        let runs = store.list_screening_runs(&added.id).unwrap();
        let primary_after = runs
            .iter()
            .find(|r| r.screener_slot == ScreenerSlot::Primary)
            .unwrap();
        assert_eq!(primary_after, &primary_run);

        let secondary_after = runs
            .iter()
            .find(|r| r.screener_slot == ScreenerSlot::Secondary)
            .unwrap();
        assert_eq!(secondary_after.id, "run-secondary");
        assert_eq!(secondary_after.created_at, 2000);
        assert_eq!(secondary_after.suggested_decision, Decision::Include);
        assert_eq!(secondary_after.reason, "Secondary revised reason");
        assert_eq!(secondary_after.primary_criterion_id, None);
        assert_eq!(secondary_after.assessments.len(), 2);
        let rev_c0 = secondary_after
            .assessments
            .iter()
            .find(|a| a.criterion_id == criteria[0].id)
            .unwrap();
        assert_eq!(rev_c0.verdict, CriterionVerdict::Met);
        assert_eq!(rev_c0.note, "Secondary revised note");
        let kept_c1 = secondary_after
            .assessments
            .iter()
            .find(|a| a.criterion_id == criteria[1].id)
            .unwrap();
        assert_eq!(kept_c1.note, "Secondary original 2");
    }

    #[cfg(unix)]
    #[test]
    fn rename_managed_pdf_handles_symlinks_collisions_originals_and_errors() {
        let dir = tempfile::tempdir().unwrap();
        let real_folder = dir.path().join("real");
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&real_folder).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let linked_folder = dir.path().join("linked");
        std::os::unix::fs::symlink(&real_folder, &linked_folder).unwrap();

        let src = real_folder.join("00006454-201602000-00004.pdf");
        let taken = real_folder.join("Smith, 2024.pdf");
        let external = outside.join("external.pdf");
        std::fs::write(&src, b"pdf-one").unwrap();
        std::fs::write(&taken, b"existing").unwrap();
        std::fs::write(&external, b"outside").unwrap();

        let store = LocusStore::open_in_memory().unwrap();
        let project = store.create_project("Review", "").unwrap();
        let mut managed = store
            .add_paper(&project.id, "Ovid", &src.display().to_string(), 3)
            .unwrap();
        let mut unmanaged = store
            .add_paper(&project.id, "External", &external.display().to_string(), 1)
            .unwrap();

        // Unmanaged file outside the folder is refused.
        assert!(!store
            .rename_managed_pdf(&mut unmanaged, &linked_folder, "Renamed")
            .unwrap());
        assert!(external.exists());

        // Symlinked folder matches canonicalized real parent and numbers collisions.
        assert!(store
            .rename_managed_pdf(&mut managed, &linked_folder, "Smith, 2024")
            .unwrap());
        assert_eq!(
            managed.original_file_name.as_deref(),
            Some("00006454-201602000-00004.pdf")
        );
        assert_eq!(
            managed.file_path,
            linked_folder.join("Smith, 2024 (2).pdf").display().to_string()
        );
        assert!(!src.exists());
        assert_eq!(std::fs::read(&taken).unwrap(), b"existing");

        // Same stem through the real (non-symlinked) path is a no-op.
        assert!(!store
            .rename_managed_pdf(&mut managed, &real_folder, "Smith, 2024 (2)")
            .unwrap());

        // Renaming again preserves original_file_name in both memory and SQLite.
        assert!(store
            .rename_managed_pdf(&mut managed, &real_folder, "Jones, 2024")
            .unwrap());
        assert_eq!(
            managed.original_file_name.as_deref(),
            Some("00006454-201602000-00004.pdf")
        );
        // Even if caller passed stale original_file_name = None, DB COALESCE preserves it.
        managed.original_file_name = None;
        assert!(store
            .rename_managed_pdf(&mut managed, &real_folder, "Brown, 2024")
            .unwrap());
        let db_paper = store.get_paper(&managed.id).unwrap().unwrap();
        assert_eq!(
            db_paper.original_file_name.as_deref(),
            Some("00006454-201602000-00004.pdf")
        );

        // Non-AlreadyExists hard_link failure (name too long) returns Ok(false) safely.
        let too_long = "a".repeat(300);
        let before_path = db_paper.file_path.clone();
        let mut stale = db_paper;
        assert!(!store
            .rename_managed_pdf(&mut stale, &real_folder, &too_long)
            .unwrap());
        assert!(Path::new(&before_path).exists());
        assert_eq!(
            store.get_paper(&managed.id).unwrap().unwrap().file_path,
            before_path
        );
    }

    #[test]
    fn persists_projects_criteria_papers_decisions_and_chat() {
        let store = LocusStore::open_in_memory().unwrap();
        let proj = store
            .create_project("Sepsis Review", "Include pediatric RCTs.")
            .unwrap();
        let criteria = store
            .replace_criteria(
                &proj.id,
                &[
                    (
                        "Pediatric population".into(),
                        "Age < 18 years".into(),
                        CriterionKind::Inclusion,
                        true,
                    ),
                    (
                        "Randomized design".into(),
                        "RCT or quasi-RCT".into(),
                        CriterionKind::Inclusion,
                        true,
                    ),
                ],
            )
            .unwrap();
        assert_eq!(criteria.len(), 2);

        let paper = store
            .add_paper(&proj.id, "Smith 2024", "/tmp/smith2024.pdf", 8)
            .unwrap();
        store
            .set_ai_suggestion(
                &paper.id,
                Decision::Exclude,
                "Adult only cohort",
                Some(&criteria[0].id),
            )
            .unwrap();

        // User decision stays completely separate from AI suggestion.
        let reloaded = store.get_paper(&paper.id).unwrap().unwrap();
        assert_eq!(reloaded.ai_suggestion, Some(Decision::Exclude));
        assert_eq!(reloaded.user_decision, None);

        store
            .set_user_decision(
                &paper.id,
                Some(Decision::Unsure),
                None,
                Some("Check Table 2"),
            )
            .unwrap();
        let reloaded = store.get_paper(&paper.id).unwrap().unwrap();
        assert_eq!(reloaded.ai_suggestion, Some(Decision::Exclude));
        assert_eq!(reloaded.user_decision, Some(Decision::Unsure));

        let cit = VerifiedCitation {
            id: "c1".into(),
            chunk_id: "p1_c1".into(),
            page: 1,
            quote: "Adults aged 18 to 65".into(),
            rects: vec![NormRect {
                x: 0.1,
                y: 0.2,
                w: 0.3,
                h: 0.02,
            }],
            verified: true,
        };
        store
            .upsert_assessment(
                &paper.id,
                &criteria[0].id,
                CriterionVerdict::NotMet,
                "Adult cohort",
                std::slice::from_ref(&cit),
                true,
                None,
            )
            .unwrap();
        assert_eq!(store.list_assessments(&paper.id).unwrap().len(), 1);

        let proposal = DecisionChangeProposal {
            suggested_decision: Decision::Include,
            reason: "Subgroup Table 2 reports pediatric arm separately".into(),
            primary_criterion_id: None,
            status: ProposalStatus::Pending,
        };
        let msg = store
            .add_chat_message(
                &paper.id,
                ChatRole::Assistant,
                "Table 2 separates children.",
                &[cit],
                Some(&proposal),
                Some("claude"),
                Some("claude-sonnet"),
            )
            .unwrap();
        let resolved = store
            .resolve_chat_proposal(&msg.id, ProposalStatus::Accepted)
            .unwrap();
        assert_eq!(
            resolved.decision_proposal.unwrap().status,
            ProposalStatus::Accepted
        );
    }
}
