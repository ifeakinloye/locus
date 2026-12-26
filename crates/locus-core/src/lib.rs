//! Core domain models, SQLite persistence, local flag scanning, export, and ReviewLens import.

pub mod calibration;
pub mod chat_text;
pub mod demo;
pub mod diagnostics;
pub mod dual_screening;
pub mod error;
pub mod export;
pub mod flags;
pub mod import_covidence;
pub mod import_reviewlens;
pub mod lifecycle;
pub mod models;
pub mod schema;
pub mod settings;
pub mod store;
pub mod transfer;
pub mod tutorial;
pub mod usage;

pub use calibration::{
    CalibrationReport, CriterionDrift, MissedInclude, compute_calibration_report,
};
pub use demo::{
    DemoWorkspace, LoadedPaper, ScriptedReply, load_demo_projects_for_swipe, load_demo_workspace,
    scripted_chat_reply,
};

pub use chat_text::{Inline, parse_chat_markdown, strip_citation_markers};
pub use diagnostics::{
    DiagnosticSettingsSummary, DiagnosticSummary, build_redacted_diagnostic_report,
    collect_diagnostic_summary,
};
pub use dual_screening::{
    CriterionDiff, DualAgreementStatus, DualViewLens, ScreenerSlot, ScreeningRun,
    compute_dual_agreement, paper_criterion_diffs,
};
pub use error::{LocusError, Result, is_corrupt_db_error};
pub use export::{
    ExclusionReasonCount, ExportPaperFilter, PrismaSummary, ai_exclusion_criterion,
    compute_prisma_summary, export_covidence_note, export_decisions_csv, export_evidence_csv,
    export_project_bibtex, export_project_csv, export_project_ris, primary_exclusion_reason,
};
pub use flags::{parse_flag_keywords, scan_document_flags};
pub use import_covidence::{
    CovidenceImportSummary, CovidenceRecord, match_pdf_to_unlinked_papers,
    match_pdfs_to_unlinked_papers, match_records_to_pdf_folder, parse_covidence_csv, parse_ris,
};
pub use import_reviewlens::{ImportSummary, import_reviewlens_projects_json};
pub use lifecycle::RemovedPaperBackup;
pub use models::*;
pub use schema::CURRENT_SCHEMA_VERSION;
pub use settings::{
    AppSettings, AppearanceSettings, AutoFormatMode, DEFAULT_LOCAL_IDLE_MINUTES,
    DEFAULT_TEXT_SCALE_PCT, MAX_TEXT_SCALE_PCT, MIN_TEXT_SCALE_PCT, TEXT_SCALE_STEP_PCT,
    sanitize_text_scale_pct,
    LocalEndpointConfig, ThemePreference, builtin_local_supported, normalize_hex_color,
};
pub use store::{
    BackupResult, DEFAULT_MAX_BACKUPS, LocusStore, list_backups, restore_backup,
};
pub use tutorial::{Lesson, STARTER_QUESTION, TutorialRecord, seed_tutorial, tutorial_answer};
pub use usage::{ProviderUsage, UsageRecord, UsageSummary, UsageTotals};
