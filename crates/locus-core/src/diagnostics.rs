//! Redacted diagnostic report generation for bug reports and troubleshooting.
//! Never includes API keys, file paths, project names, paper metadata, PDF text, or user notes.

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::settings::{AutoFormatMode, ThemePreference};
use crate::store::LocusStore;

/// Non-sensitive subset of [`crate::AppSettings`] safe to include in diagnostic reports.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticSettingsSummary {
    pub theme_mode: ThemePreference,
    pub glass: bool,
    pub max_concurrency: u32,
    pub auto_ocr_scanned: bool,
    pub send_table_figure_images: bool,
    pub auto_check_updates: bool,
    pub rename_managed_pdfs: bool,
    pub auto_format_pdfs: AutoFormatMode,
    pub primary_provider: String,
    pub secondary_provider_configured: bool,
    pub library_folder_configured: bool,
}

/// Structured, redacted snapshot of local application state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticSummary {
    pub app_version: String,
    pub os: String,
    pub arch: String,
    pub timestamp_utc: String,
    pub schema_version: i64,
    pub project_count: usize,
    pub paper_count: usize,
    pub ocr_cached_page_count: usize,
    pub backup_count: usize,
    pub settings: DiagnosticSettingsSummary,
}

impl DiagnosticSummary {
    /// Format the summary as a plain-text block safe to paste into a support request.
    pub fn to_report_text(&self) -> String {
        let theme = match self.settings.theme_mode {
            ThemePreference::System => "system",
            ThemePreference::Light => "light",
            ThemePreference::Dark => "dark",
        };
        let auto_format_pdfs = match self.settings.auto_format_pdfs {
            AutoFormatMode::Off => "off",
            AutoFormatMode::Offline => "offline",
            AutoFormatMode::Online => "online",
        };
        let lines = [
            "Locus Diagnostic Report (Redacted)".to_string(),
            format!("App version: {}", self.app_version),
            format!("Platform: {} ({})", self.os, self.arch),
            format!("Timestamp (UTC): {}", self.timestamp_utc),
            format!("DB schema version: {}", self.schema_version),
            format!("Projects: {}", self.project_count),
            format!("Papers: {}", self.paper_count),
            format!("OCR cached pages: {}", self.ocr_cached_page_count),
            format!("Backups: {}", self.backup_count),
            String::new(),
            "Settings (sanitized):".to_string(),
            format!("  theme_mode: {theme}"),
            format!("  glass: {}", self.settings.glass),
            format!("  max_concurrency: {}", self.settings.max_concurrency),
            format!("  auto_ocr_scanned: {}", self.settings.auto_ocr_scanned),
            format!(
                "  send_table_figure_images: {}",
                self.settings.send_table_figure_images
            ),
            format!("  auto_check_updates: {}", self.settings.auto_check_updates),
            format!(
                "  rename_managed_pdfs: {}",
                self.settings.rename_managed_pdfs
            ),
            format!("  auto_format_pdfs: {auto_format_pdfs}"),
            format!("  primary_provider: {}", self.settings.primary_provider),
            format!(
                "  secondary_provider_configured: {}",
                self.settings.secondary_provider_configured
            ),
            format!(
                "  library_folder_configured: {}",
                self.settings.library_folder_configured
            ),
        ];
        lines.join("\n")
    }
}

fn sanitize_provider_name(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "claude" | "anthropic" | "anthropic_api" | "codex" | "openai" | "openai_api"
        | "openrouter" | "gemini" | "gemini_api" | "antigravity" | "ollama" | "local" => lower,
        _ => "custom".to_string(),
    }
}

/// Collect aggregate counts and sanitized settings without reading paths, titles, or text content.
pub fn collect_diagnostic_summary(
    app_version: &str,
    store: &LocusStore,
) -> Result<DiagnosticSummary> {
    let (schema_version, project_count, paper_count, ocr_cached_page_count) =
        store.diagnostic_counts()?;
    let backup_count = store.list_backups()?.len();
    let settings = store.load_settings()?;

    Ok(DiagnosticSummary {
        app_version: app_version.trim().replace(['\r', '\n'], " "),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        timestamp_utc: Utc::now().to_rfc3339(),
        schema_version,
        project_count,
        paper_count,
        ocr_cached_page_count,
        backup_count,
        settings: DiagnosticSettingsSummary {
            theme_mode: settings.theme_mode,
            glass: settings.appearance.glass,
            max_concurrency: settings.max_concurrency,
            auto_ocr_scanned: settings.auto_ocr_scanned,
            send_table_figure_images: settings.send_table_figure_images,
            auto_check_updates: settings.auto_check_updates,
            rename_managed_pdfs: settings.rename_managed_pdfs,
            auto_format_pdfs: settings.auto_format_pdfs,
            primary_provider: sanitize_provider_name(&settings.primary_provider),
            secondary_provider_configured: settings
                .secondary_provider
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
            library_folder_configured: settings
                .library_folder
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
        },
    })
}

/// Build a redacted plain-text diagnostic report ready for copying into a bug report.
pub fn build_redacted_diagnostic_report(app_version: &str, store: &LocusStore) -> Result<String> {
    Ok(collect_diagnostic_summary(app_version, store)?.to_report_text())
}
