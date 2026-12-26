//! Opens the store behind a session and fills it when the session is a demo or a folder.
//!
//! Every session runs on a `LocusStore`. Demos and `--papers-dir` use one held in memory, so
//! the rest of the app saves the same way everywhere and never asks which kind it has.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use locus_ai::ProviderBilling;
use locus_core::{
    AppSettings, Decision, DemoWorkspace, LocusStore, Project, UsageRecord,
    load_demo_projects_for_swipe, load_demo_workspace,
};

use crate::cli::WorkspaceSource;
use crate::workspace::Workspace;

const REVIEWLENS_IMPORTED: &str = "reviewlens_imported";
/// The order the user dragged their projects into, as a JSON array of ids.
pub const PROJECT_ORDER: &str = "project_order";
/// Persistent per-slot screening failures, stored as a JSON array in `app_prefs`.
pub const FAILED_SCREENS_PREF: &str = "failed_screens_v1";

pub fn load_failed_screens(store: &LocusStore) -> Vec<crate::ai_bridge::FailedScreen> {
    let Ok(Some(json)) = store.get_pref(FAILED_SCREENS_PREF) else {
        return Vec::new();
    };
    serde_json::from_str(&json).unwrap_or_default()
}

pub fn save_failed_screens(
    store: &LocusStore,
    items: &[crate::ai_bridge::FailedScreen],
) -> locus_core::Result<()> {
    let json = serde_json::to_string(items)?;
    store.set_pref(FAILED_SCREENS_PREF, &json)
}

/// Structured database recovery metadata when opening the library fails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DbRecoveryInfo {
    pub error: String,
    pub db_path: PathBuf,
    pub backups: Vec<PathBuf>,
    pub is_corrupt: bool,
}

impl DbRecoveryInfo {
    pub fn latest_backup(&self) -> Option<&Path> {
        self.backups.first().map(PathBuf::as_path)
    }

    pub fn restore_latest_backup(&self) -> locus_core::Result<PathBuf> {
        let backup = self.latest_backup().ok_or_else(|| {
            locus_core::LocusError::Invalid("No backup available to restore.".into())
        })?;
        locus_core::restore_backup(backup, &self.db_path)?;
        Ok(backup.to_path_buf())
    }
}

pub struct Session {
    pub store: Arc<LocusStore>,
    /// Chat replies are scripted, so a demo works without an account.
    pub scripted_chat: bool,
    /// Where the tutorial keeps its PDFs. `None` leaves them in the temp folder.
    pub tutorial_dir: Option<PathBuf>,
    pub tutorial: Option<locus_core::TutorialRecord>,
    pub settings: AppSettings,
    pub settings_existed: bool,
    pub projects: Vec<Project>,
    pub workspace: Option<Workspace>,
    pub reviewlens_file: Option<PathBuf>,
    /// Shown to the user, who would otherwise not know that nothing is being saved.
    pub problem: Option<String>,
    /// Structured recovery details when `LocusStore::open` failed on a database path.
    pub db_open_error: Option<DbRecoveryInfo>,
}

impl Session {
    pub fn open(source: &WorkspaceSource) -> Self {
        let (store, problem, db_open_error) = match source {
            WorkspaceSource::Database(path) => match LocusStore::open(path) {
                Ok(store) => (store, None, None),
                Err(e) => {
                    let db_dir = path
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or_else(|| Path::new("."));
                    let backups = locus_core::list_backups(db_dir).unwrap_or_default();
                    let recovery = DbRecoveryInfo {
                        error: e.to_string(),
                        db_path: path.clone(),
                        backups,
                        is_corrupt: locus_core::is_corrupt_db_error(&e),
                    };
                    (
                        memory_store(),
                        Some(format!(
                            "Couldn't open your library, so changes won't be saved. {e}"
                        )),
                        Some(recovery),
                    )
                }
            },
            WorkspaceSource::Demo | WorkspaceSource::PapersDir(_) => (memory_store(), None, None),
        };
        let mut session = Self {
            store: Arc::new(store),
            scripted_chat: *source == WorkspaceSource::Demo,
            tutorial: None,
            tutorial_dir: match source {
                WorkspaceSource::Database(path) => {
                    path.parent().map(|dir| dir.join("Tutorial papers"))
                }
                _ => None,
            },
            settings: AppSettings::default(),
            settings_existed: false,
            projects: Vec::new(),
            workspace: None,
            reviewlens_file: None,
            problem,
            db_open_error,
        };
        if let Err(e) = session.fill(source) {
            session
                .problem
                .get_or_insert_with(|| format!("Couldn't load your projects. {e}"));
        }
        session
    }

    fn fill(&mut self, source: &WorkspaceSource) -> locus_core::Result<()> {
        let (settings, existed) = self.store.load_settings_with_presence()?;
        self.settings = settings;
        self.settings_existed = existed;
        match source {
            WorkspaceSource::Database(_) => {
                self.reviewlens_file = reviewlens_file(&self.store);
            }
            WorkspaceSource::Demo => {
                for demo in &load_demo_projects_for_swipe() {
                    let (project, opening) = add_demo_project(&self.store, demo, None)?;
                    if self.settings.last_project_id.is_none() {
                        self.settings.last_project_id = Some(project.id);
                        self.settings.last_paper_id = opening;
                    }
                }
            }
            WorkspaceSource::PapersDir(dir) => add_folder_project(&self.store, dir)?,
        }
        self.tutorial = locus_core::TutorialRecord::load(&self.store);
        self.projects = self.store.list_projects()?;
        apply_project_order(&self.store, &mut self.projects);
        let last = self.settings.last_project_id.as_deref();
        let project = self
            .projects
            .iter()
            .find(|p| Some(p.id.as_str()) == last)
            .or(self.projects.first());
        if let Some(project) = project {
            self.workspace = Some(Workspace::load(
                &self.store,
                project.clone(),
                self.settings.last_paper_id.as_deref(),
            )?);
        }
        Ok(())
    }
}

/// Put projects in the user's order. Ones it doesn't list, such as new ones, stay after the
/// rest in the order they came.
pub fn apply_project_order(store: &LocusStore, projects: &mut [Project]) {
    let Ok(Some(json)) = store.get_pref(PROJECT_ORDER) else {
        return;
    };
    let Ok(order) = serde_json::from_str::<Vec<String>>(&json) else {
        return;
    };
    let rank: HashMap<&str, usize> = order.iter().map(String::as_str).zip(0..).collect();
    projects.sort_by_key(|p| rank.get(p.id.as_str()).copied().unwrap_or(usize::MAX));
}

fn memory_store() -> LocusStore {
    LocusStore::open_in_memory().expect("SQLite can always open an in-memory database")
}

/// Legacy migration is opt-in. Never probe a personal library during onboarding.
fn reviewlens_file(store: &LocusStore) -> Option<PathBuf> {
    if store.get_pref(REVIEWLENS_IMPORTED).ok()?.is_some() {
        return None;
    }
    let path = PathBuf::from(std::env::var_os("LOCUS_REVIEWLENS_IMPORT")?);
    path.is_file().then_some(path)
}

pub fn import_reviewlens(store: &LocusStore, path: &Path) -> locus_core::Result<usize> {
    let summary = locus_core::import_reviewlens_projects_json(path, store)?;
    store.set_pref(REVIEWLENS_IMPORTED, "yes")?;
    Ok(summary.projects_imported)
}

fn add_demo_project(
    store: &LocusStore,
    demo: &DemoWorkspace,
    pdf_dir: Option<&Path>,
) -> locus_core::Result<(Project, Option<String>)> {
    let (project, criterion_ids) = save_protocol(store, demo)?;
    if let Some(dir) = pdf_dir {
        std::fs::create_dir_all(dir)?;
    }

    let mut opening_paper = None;
    for (idx, loaded) in demo.papers.iter().enumerate() {
        let mut path = PathBuf::from(&loaded.paper.file_path);
        if let (Some(dir), Some(name)) = (pdf_dir, path.file_name()) {
            let kept = dir.join(name);
            std::fs::copy(&path, &kept)?;
            path = kept;
        }
        let paper = store.add_paper(
            &project.id,
            &loaded.paper.title,
            &path.display().to_string(),
            loaded.paper.page_count,
        )?;
        if idx == demo.selected_index {
            opening_paper = Some(paper.id.clone());
        }
        let source = &loaded.paper;
        store.set_paper_citation(
            &paper.id,
            source.authors_year.as_deref(),
            source.full_title.as_deref(),
        )?;
        store.set_paper_pinned(&paper.id, source.pinned)?;

        let new_id =
            |old: &Option<String>| old.as_deref().and_then(|id| criterion_ids.get(id).cloned());
        if let Some(suggestion) = loaded.paper.ai_suggestion {
            let mut assessments = loaded.assessments.clone();
            for a in &mut assessments {
                a.id = new_uuid();
                a.paper_id = paper.id.clone();
                a.criterion_id = criterion_ids[&a.criterion_id].clone();
            }
            store.update_paper_ai_result(
                &paper.id,
                suggestion,
                loaded.paper.ai_reason.as_deref().unwrap_or_default(),
                new_id(&loaded.paper.ai_primary_criterion_id).as_deref(),
                &assessments,
            )?;
        }
        if let Some(decision) = loaded.paper.user_decision {
            let reason = new_id(&loaded.paper.ai_primary_criterion_id)
                .filter(|_| decision == Decision::Exclude);
            store.set_user_decision(&paper.id, Some(decision), reason.as_deref(), None)?;
        }
        store.set_paper_settled(&paper.id, source.settled)?;
        for message in &loaded.chat {
            let mut message = message.clone();
            message.id = new_uuid();
            message.paper_id = paper.id.clone();
            store.save_chat_message(&message)?;
        }
    }
    Ok((project, opening_paper))
}

/// Save the sample's project, criteria and flags. The map gives each sample criterion ID its
/// saved one.
fn save_protocol(
    store: &LocusStore,
    demo: &DemoWorkspace,
) -> locus_core::Result<(Project, HashMap<String, String>)> {
    let mut project = store.create_project(&demo.project.name, &demo.project.protocol_text)?;
    store.set_project_symbol(&project.id, demo.project.symbol.as_deref())?;
    project.symbol.clone_from(&demo.project.symbol);
    let mut criterion_ids = HashMap::new();
    for c in &demo.criteria {
        let saved =
            store.add_criterion(&project.id, &c.title, &c.description, c.kind, c.approved)?;
        criterion_ids.insert(c.id.clone(), saved.id);
    }
    for flag in &demo.flags {
        store.add_flag(
            &project.id,
            &flag.name,
            flag.polarity,
            &flag.terms,
            flag.enabled,
        )?;
    }
    Ok((project, criterion_ids))
}

/// A project over a folder of PDFs, with the sample project's criteria and flags. The files are
/// only listed here. Each one is opened later, off the main thread.
fn add_folder_project(store: &LocusStore, dir: &Path) -> locus_core::Result<()> {
    let (project, _) = save_protocol(store, &load_demo_workspace())?;
    for (title, path) in locus_core::demo::load_real_papers_dir(dir) {
        store.add_paper(&project.id, &title, &path.display().to_string(), 0)?;
    }
    Ok(())
}

pub fn new_uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Midnight today on the user's clock, where the daily spend limit starts counting.
pub fn start_of_today_ms() -> i64 {
    let now = chrono::Local::now();
    now.date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|midnight| midnight.and_local_timezone(chrono::Local).earliest())
        .unwrap_or(now)
        .timestamp_millis()
}

/// Only API-billed and unknown-billing runs contribute billable cost. Flat-rate
/// subscriptions and local models never store notional USD amounts.
pub fn billable_cost_usd(billing: ProviderBilling, raw_cost_usd: f64) -> Option<f64> {
    match billing {
        ProviderBilling::Subscription | ProviderBilling::Local => None,
        ProviderBilling::Api | ProviderBilling::Unknown => {
            (raw_cost_usd > 0.0).then_some(raw_cost_usd)
        }
    }
}

/// Why a new AI run should not start, if a limit in Settings has been reached for `billings`.
///
/// The daily USD spend cap applies only when at least one target is `Api` or `Unknown`.
/// Local runs are excluded from both the session token total and session token blocking.
pub fn limit_reached(
    store: &LocusStore,
    settings: &AppSettings,
    session_start_ms: i64,
    billings: &[ProviderBilling],
) -> Option<&'static str> {
    let check_spend = billings.is_empty()
        || billings
            .iter()
            .any(|b| matches!(b, ProviderBilling::Api | ProviderBilling::Unknown));
    let check_tokens = billings.is_empty() || billings.iter().any(|b| *b != ProviderBilling::Local);
    if !check_spend && !check_tokens {
        return None;
    }
    let summary = |since: i64| store.summarize_usage(Some(since)).unwrap_or_default();
    if check_spend
        && let Some(limit) = settings.daily_cost_limit_usd
        && summary(start_of_today_ms()).totals.cost_usd >= limit
    {
        return Some("You've reached today's spending limit.");
    }
    if check_tokens && let Some(limit) = settings.session_token_limit {
        let non_local_tokens: u64 = summary(session_start_ms)
            .by_provider
            .iter()
            .filter(|p| p.provider != "local")
            .map(|p| p.totals.total_tokens())
            .sum();
        if non_local_tokens >= limit {
            return Some("You've reached this session's token limit.");
        }
    }
    None
}

pub struct UsageOf<'a> {
    pub project_id: &'a str,
    pub paper_id: Option<&'a str>,
    pub provider: &'a str,
    pub model: &'a str,
    pub operation: &'a str,
    pub billing: ProviderBilling,
}

pub fn usage_record(of: UsageOf<'_>, usage: locus_ai::UsageMetrics) -> UsageRecord {
    UsageRecord {
        id: new_uuid(),
        project_id: Some(of.project_id.to_string()),
        paper_id: of.paper_id.map(String::from),
        provider: of.provider.to_string(),
        model: of.model.to_string(),
        operation: of.operation.to_string(),
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        cost_usd: billable_cost_usd(of.billing, usage.cost_usd),
        duration_ms: usage.duration_ms,
        created_at: now_ms(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tutorial_survives_a_restart_with_its_results() {
        let dir = tempfile::tempdir().unwrap();
        let source = WorkspaceSource::Database(dir.path().join("locus.db"));

        let first = Session::open(&source);
        assert!(first.workspace.is_none(), "a new library has no projects");
        assert!(first.problem.is_none() && first.tutorial.is_none());
        let record =
            locus_core::seed_tutorial(&first.store, first.tutorial_dir.as_deref().unwrap())
                .unwrap();
        let mut settings = first.settings.clone();
        settings.last_project_id = Some(record.project_id.clone());
        settings.last_paper_id = Some(record.paper_ids[0].clone());
        first.store.save_settings(&settings).unwrap();
        drop(first);

        let second = Session::open(&source);
        assert_eq!(second.tutorial.as_ref(), Some(&record));
        let ws = second.workspace.expect("the last project reopens");
        assert_eq!((ws.papers.len(), ws.criteria.len()), (3, 4));
        let paper = ws.current().unwrap();
        assert_eq!(paper.paper.id, record.paper_ids[0]);
        assert_eq!(paper.paper.ai_suggestion, Some(Decision::Exclude));
        assert_eq!(paper.assessments.len(), 4);
        let file = Path::new(&paper.paper.file_path);
        assert!(file.starts_with(dir.path().join("Tutorial papers")) && file.is_file());
    }

    #[test]
    fn an_unusable_library_is_reported_instead_of_silently_losing_work() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().to_path_buf();
        let session = Session::open(&WorkspaceSource::Database(db_path.clone()));
        assert!(session.problem.unwrap().contains("won't be saved"));
        let recovery = session.db_open_error.expect("recovery info populated");
        assert_eq!(recovery.db_path, db_path);
        assert!(!recovery.error.is_empty());
        assert!(recovery.backups.is_empty());
    }

    #[test]
    fn db_open_error_lists_and_restores_latest_backup() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("locus.db");
        let store = LocusStore::open(&db_path).unwrap();
        let p = store.create_project("Saved Review", "Proto").unwrap();
        let backup = store.create_rolling_backup(5).unwrap().unwrap();
        drop(store);

        // Corrupt the live database file.
        std::fs::write(&db_path, b"not a valid sqlite database").unwrap();

        let session = Session::open(&WorkspaceSource::Database(db_path.clone()));
        let recovery = session.db_open_error.expect("corrupt db returns recovery info");
        assert_eq!(recovery.db_path, db_path);
        assert_eq!(recovery.latest_backup(), Some(backup.as_path()));

        let restored = recovery.restore_latest_backup().unwrap();
        assert_eq!(restored, backup);
        let reopened = LocusStore::open(&db_path).unwrap();
        let projects = reopened.list_projects().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].id, p.id);
    }

    #[test]
    fn a_demo_opens_both_projects_with_settled_papers() {
        let session = Session::open(&WorkspaceSource::Demo);
        let symbols: Vec<_> = session
            .projects
            .iter()
            .map(|p| (p.symbol.as_deref(), p.name.as_str()))
            .collect();
        assert_eq!(
            symbols,
            [
                (Some("\u{1F9EC}"), "Adolescent Anxiety CBT"),
                (Some("\u{1F9E0}"), "Pediatric Sleep CBT"),
            ]
        );
        let ws = session.workspace.unwrap();
        assert_eq!(ws.project.name, "Adolescent Anxiety CBT");
        assert_eq!(ws.papers.iter().filter(|e| e.paper.settled).count(), 2);
        assert!(ws.papers.iter().all(|e| e.paper.full_title.is_some()));
        assert_eq!(
            session
                .store
                .list_papers(&session.projects[1].id)
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn a_folder_lists_its_papers_without_opening_them() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("b_study.pdf"), "not a pdf").unwrap();
        std::fs::write(dir.path().join("a_study.pdf"), "not a pdf").unwrap();
        std::fs::write(dir.path().join("notes.txt"), "").unwrap();
        let session = Session::open(&WorkspaceSource::PapersDir(dir.path().to_path_buf()));
        let ws = session.workspace.unwrap();
        let titles: Vec<_> = ws.papers.iter().map(|e| e.paper.title.as_str()).collect();
        assert_eq!(titles, ["a study", "b study"]);
    }

    #[test]
    fn limits_stop_new_runs_only_once_spent() {
        let store = memory_store();
        let mut settings = AppSettings::default();
        assert_eq!(
            limit_reached(&store, &settings, 0, &[ProviderBilling::Api]),
            None
        );

        let of = |provider, billing| UsageOf {
            project_id: "p",
            paper_id: None,
            provider,
            model: "m",
            operation: "screening",
            billing,
        };
        let usage = locus_ai::UsageMetrics {
            input_tokens: 900,
            output_tokens: 100,
            cost_usd: 0.5,
            duration_ms: 1,
        };
        settings.daily_cost_limit_usd = Some(0.75);
        settings.session_token_limit = Some(1_500);
        store
            .record_usage(&usage_record(of("openrouter", ProviderBilling::Api), usage))
            .unwrap();
        assert_eq!(
            limit_reached(&store, &settings, 0, &[ProviderBilling::Api]),
            None
        );
        store
            .record_usage(&usage_record(of("openrouter", ProviderBilling::Api), usage))
            .unwrap();
        assert!(
            limit_reached(&store, &settings, 0, &[ProviderBilling::Api])
                .unwrap()
                .contains("spending")
        );
        assert_eq!(
            limit_reached(&store, &settings, 0, &[ProviderBilling::Subscription])
                .unwrap()
                .contains("token"),
            true,
            "subscriptions skip the spend cap"
        );
        assert_eq!(
            limit_reached(&store, &settings, 0, &[ProviderBilling::Local]),
            None,
            "local runs skip both spend and token caps"
        );
        settings.daily_cost_limit_usd = None;
        assert!(
            limit_reached(&store, &settings, 0, &[ProviderBilling::Api])
                .unwrap()
                .contains("token")
        );
        assert_eq!(
            limit_reached(&store, &settings, now_ms() + 1_000, &[ProviderBilling::Api]),
            None,
            "earlier sessions do not count"
        );
    }
}
