//! App-wide settings, stored as one row.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{LocusError, Result};
use crate::store::{LocusStore, now_ts};

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

/// Controls automatic background metadata extraction and renaming for imported/synced PDFs.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoFormatMode {
    Off,
    #[default]
    Offline,
    Online,
}

pub const MIN_TEXT_SCALE_PCT: u16 = 80;
pub const MAX_TEXT_SCALE_PCT: u16 = 150;
pub const DEFAULT_TEXT_SCALE_PCT: u16 = 100;
pub const TEXT_SCALE_STEP_PCT: i32 = 10;

pub fn sanitize_text_scale_pct(pct: u16) -> u16 {
    if pct == 0 {
        DEFAULT_TEXT_SCALE_PCT
    } else {
        pct.clamp(MIN_TEXT_SCALE_PCT, MAX_TEXT_SCALE_PCT)
    }
}

/// Appearance preferences beyond `theme_mode`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppearanceSettings {
    /// Canonical `#RRGGBB` seed for adaptive surface tinting. `None` is Neutral.
    pub surface: Option<String>,
    /// Canonical `#RRGGBB` seed for accent buttons/switches/selection. `None` is default ink/blue.
    pub accent: Option<String>,
    /// Behind-window translucency (macOS Liquid Glass style). Off by default.
    pub glass: bool,
    /// 0..=100 glass translucency percentage.
    pub translucency: u8,
    /// 0..=100 Arc/Zen-style monochrome surface grain overlay intensity.
    pub grain: u8,
    /// Selected UI font family name. `None` uses the system UI font.
    pub font_family: Option<String>,
    /// Optional path to a user-uploaded `.ttf`/`.otf` font file copied into app support.
    pub custom_font_path: Option<String>,
    /// UI text zoom percentage (`80..=150`, default `100`).
    pub text_scale_pct: u16,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            surface: None,
            accent: None,
            glass: false,
            translucency: 35,
            grain: 0,
            font_family: None,
            custom_font_path: None,
            text_scale_pct: DEFAULT_TEXT_SCALE_PCT,
        }
    }
}

/// Whether this platform supports the built-in Apple Silicon local inference engine.
pub const fn builtin_local_supported() -> bool {
    cfg!(all(target_os = "macos", target_arch = "aarch64"))
}

/// Local inference server endpoint configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LocalEndpointConfig {
    BuiltIn,
    Ollama,
    LmStudio,
    Custom {
        base_url: String,
        #[serde(default)]
        context_tokens: Option<u32>,
    },
}

impl Default for LocalEndpointConfig {
    fn default() -> Self {
        if builtin_local_supported() {
            Self::BuiltIn
        } else {
            Self::Ollama
        }
    }
}

pub(crate) const LOCAL_SCHEMA_VERSION: u8 = 1;
pub const DEFAULT_LOCAL_IDLE_MINUTES: u16 = 5;

pub(crate) fn sanitize_local_idle_minutes(minutes: u16) -> u16 {
    match minutes {
        5 | 15 | 60 => minutes,
        _ => DEFAULT_LOCAL_IDLE_MINUTES,
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct LocalMigrationFacts {
    pub builtin_supported: bool,
    pub has_local_usage: bool,
}

/// Migrate a loaded `AppSettings` using the raw JSON map *before* defaults are merged in.
pub(crate) fn migrate_local(
    raw: &serde_json::Map<String, Value>,
    s: &mut AppSettings,
    f: LocalMigrationFacts,
) {
    if !f.builtin_supported && s.local_endpoint == LocalEndpointConfig::BuiltIn {
        s.local_endpoint = LocalEndpointConfig::Ollama;
    }
    if raw.contains_key("localSchema") {
        return;
    }
    let used = f.has_local_usage
        || s.primary_provider == "local"
        || s.secondary_provider.as_deref() == Some("local");
    if !raw.contains_key("localEndpoint") && used {
        // Older rows saved before `localEndpoint` existed used Ollama implicitly.
        s.local_endpoint = LocalEndpointConfig::Ollama;
    } else if s.local_endpoint == LocalEndpointConfig::Ollama && f.builtin_supported && !used {
        s.local_endpoint = LocalEndpointConfig::BuiltIn;
    }
    s.local_schema = LOCAL_SCHEMA_VERSION;
}

fn default_true() -> bool {
    true
}

/// Fields missing from an older saved row take their default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    /// Where Locus keeps one folder of PDFs per project. `None` until one is chosen.
    pub library_folder: Option<String>,
    pub primary_provider: String,
    /// `None` uses the preferred model for the provider. The same holds for the other models.
    pub primary_model: Option<String>,
    /// `None` turns dual screening off.
    pub secondary_provider: Option<String>,
    pub secondary_model: Option<String>,
    pub openrouter_model: Option<String>,
    #[serde(default)]
    pub local_endpoint: LocalEndpointConfig,
    /// Schema marker for local endpoint migrations. Defaults write `1`.
    pub local_schema: u8,
    /// Minutes of inactivity before unloading a built-in model (`5`, `15`, or `60`).
    pub local_idle_minutes: u16,
    /// Accepted model license/terms versions keyed by terms id.
    pub accepted_model_terms: BTreeMap<String, String>,
    /// Retained only for reading older saved rows; never written by new code.
    #[serde(default)]
    pub local_model: Option<String>,
    /// `low`, `medium`, `high` or `max`. `None` uses Medium when available.
    pub reasoning_effort: Option<String>,
    /// Thinking effort for the second screener. `None` follows `reasoning_effort`.
    pub secondary_reasoning_effort: Option<String>,
    pub max_concurrency: u32,
    pub session_token_limit: Option<u64>,
    pub daily_cost_limit_usd: Option<f64>,
    pub theme_mode: ThemePreference,
    pub appearance: AppearanceSettings,
    pub show_tooltips: bool,
    pub disable_animations: bool,
    #[serde(default = "default_true")]
    pub rename_managed_pdfs: bool,
    #[serde(default)]
    pub auto_format_pdfs: AutoFormatMode,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    pub remember_right_tab: bool,
    pub send_table_figure_images: bool,
    pub auto_ocr_scanned: bool,
    pub last_project_id: Option<String>,
    pub last_paper_id: Option<String>,
    pub last_tab: String,
    pub left_sidebar_width: f32,
    pub right_sidebar_width: f32,
    /// The height of the flags pane in the right sidebar.
    pub flags_pane_height: f32,
    /// How tightly paper rows are packed. Zero is the standard density.
    pub row_density: u8,
    pub right_sidebar_collapsed: bool,
    pub default_right_tab: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            library_folder: None,
            primary_provider: "claude".into(),
            primary_model: None,
            secondary_provider: None,
            secondary_model: None,
            openrouter_model: None,
            local_endpoint: LocalEndpointConfig::default(),
            local_schema: LOCAL_SCHEMA_VERSION,
            local_idle_minutes: DEFAULT_LOCAL_IDLE_MINUTES,
            accepted_model_terms: BTreeMap::new(),
            local_model: None,
            reasoning_effort: None,
            secondary_reasoning_effort: None,
            max_concurrency: 2,
            session_token_limit: None,
            daily_cost_limit_usd: None,
            theme_mode: ThemePreference::System,
            appearance: AppearanceSettings::default(),
            show_tooltips: true,
            disable_animations: false,
            rename_managed_pdfs: true,
            auto_format_pdfs: AutoFormatMode::Offline,
            auto_check_updates: true,
            remember_right_tab: true,
            send_table_figure_images: true,
            auto_ocr_scanned: true,
            last_project_id: None,
            last_paper_id: None,
            last_tab: "criteria".into(),
            left_sidebar_width: 264.0,
            right_sidebar_width: 372.0,
            flags_pane_height: 148.0,
            row_density: 0,
            right_sidebar_collapsed: false,
            default_right_tab: "chat".into(),
        }
    }
}

pub fn normalize_hex_color(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("#{}", hex.to_ascii_uppercase()))
}

fn trimmed_folder(folder: Option<&str>) -> Option<String> {
    folder
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .map(str::to_string)
}

fn sanitize_loaded_settings_for(mut settings: AppSettings, builtin_supported: bool) -> AppSettings {
    settings.library_folder = trimmed_folder(settings.library_folder.as_deref());
    settings.local_idle_minutes = sanitize_local_idle_minutes(settings.local_idle_minutes);
    settings.appearance.text_scale_pct =
        sanitize_text_scale_pct(settings.appearance.text_scale_pct);
    if !builtin_supported && settings.local_endpoint == LocalEndpointConfig::BuiltIn {
        settings.local_endpoint = LocalEndpointConfig::Ollama;
    }
    let defaults = AppSettings::default();
    if settings.max_concurrency == 0 {
        settings.max_concurrency = defaults.max_concurrency;
    }
    if let Some(limit) = settings.daily_cost_limit_usd
        && (!limit.is_finite() || limit < 0.0)
    {
        settings.daily_cost_limit_usd = None;
    }
    if !settings.left_sidebar_width.is_finite() || settings.left_sidebar_width < 0.0 {
        settings.left_sidebar_width = defaults.left_sidebar_width;
    }
    if !settings.right_sidebar_width.is_finite() || settings.right_sidebar_width < 0.0 {
        settings.right_sidebar_width = defaults.right_sidebar_width;
    }
    if !settings.flags_pane_height.is_finite() || settings.flags_pane_height < 0.0 {
        settings.flags_pane_height = defaults.flags_pane_height;
    }
    settings.appearance.translucency = settings.appearance.translucency.min(100);
    settings.appearance.grain = settings.appearance.grain.min(100);
    settings.appearance.surface = settings
        .appearance
        .surface
        .as_deref()
        .and_then(normalize_hex_color);
    settings.appearance.accent = settings
        .appearance
        .accent
        .as_deref()
        .and_then(normalize_hex_color);
    if let Some(effort) = settings.reasoning_effort.as_deref() {
        let lower = effort.trim().to_ascii_lowercase();
        if matches!(lower.as_str(), "low" | "medium" | "high" | "max") {
            settings.reasoning_effort = Some(lower);
        } else {
            settings.reasoning_effort = None;
        }
    }
    if let Some(effort) = settings.secondary_reasoning_effort.as_deref() {
        let lower = effort.trim().to_ascii_lowercase();
        if matches!(lower.as_str(), "low" | "medium" | "high" | "max") {
            settings.secondary_reasoning_effort = Some(lower);
        } else {
            settings.secondary_reasoning_effort = None;
        }
    }
    settings
}

fn default_settings_for(builtin_supported: bool) -> AppSettings {
    let mut defaults = AppSettings::default();
    if !builtin_supported {
        defaults.local_endpoint = LocalEndpointConfig::Ollama;
    } else {
        defaults.local_endpoint = LocalEndpointConfig::BuiltIn;
    }
    defaults
}

fn merge_json_object(incoming: &serde_json::Map<String, Value>, builtin_supported: bool) -> AppSettings {
    let defaults = default_settings_for(builtin_supported);
    if let Ok(settings) = serde_json::from_value::<AppSettings>(Value::Object(incoming.clone())) {
        return settings;
    }
    let mut base = serde_json::to_value(&defaults)
        .ok()
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    for (k, v) in incoming {
        if k == "appearance"
            && let (Some(Value::Object(base_app)), Value::Object(inc_app)) =
                (base.get_mut("appearance"), v.clone())
        {
            for (ak, av) in inc_app {
                let mut probe = base_app.clone();
                probe.insert(ak.clone(), av.clone());
                if serde_json::from_value::<AppearanceSettings>(Value::Object(probe)).is_ok() {
                    base_app.insert(ak, av);
                }
            }
            continue;
        }
        let mut probe = base.clone();
        probe.insert(k.clone(), v.clone());
        if serde_json::from_value::<AppSettings>(Value::Object(probe)).is_ok() {
            base.insert(k.clone(), v.clone());
        }
    }
    serde_json::from_value(Value::Object(base)).unwrap_or(defaults)
}

pub(crate) fn load_settings_from_raw(raw: &str, facts: LocalMigrationFacts) -> AppSettings {
    let Ok(Value::Object(incoming)) = serde_json::from_str::<Value>(raw) else {
        return sanitize_loaded_settings_for(
            default_settings_for(facts.builtin_supported),
            facts.builtin_supported,
        );
    };
    let mut settings = merge_json_object(&incoming, facts.builtin_supported);
    migrate_local(&incoming, &mut settings, facts);
    sanitize_loaded_settings_for(settings, facts.builtin_supported)
}

impl LocusStore {
    /// The saved settings along with whether a row was already persisted.
    pub fn load_settings_with_presence(&self) -> Result<(AppSettings, bool)> {
        let (json, has_local_usage) = {
            let conn = self.lock_conn()?;
            let json: Option<String> = conn
                .query_row(
                    "SELECT settings_json FROM app_settings WHERE id = 1",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            let has_local_usage = if json.is_some() {
                conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM usage_records WHERE provider = 'local')",
                    [],
                    |r| r.get::<_, bool>(0),
                )?
            } else {
                false
            };
            (json, has_local_usage)
        };
        let builtin_supported = builtin_local_supported();
        match json {
            Some(json) => {
                let facts = LocalMigrationFacts {
                    builtin_supported,
                    has_local_usage,
                };
                Ok((load_settings_from_raw(&json, facts), true))
            }
            None => Ok((
                sanitize_loaded_settings_for(
                    default_settings_for(builtin_supported),
                    builtin_supported,
                ),
                false,
            )),
        }
    }

    /// The saved settings, or the defaults when nothing has been saved.
    pub fn load_settings(&self) -> Result<AppSettings> {
        Ok(self.load_settings_with_presence()?.0)
    }

    /// Rejects a concurrency of zero, which would stall the queue, a cost limit or layout size
    /// that is negative or not finite, malformed colors/percentages, and an unknown reasoning
    /// effort. The effort is saved in lowercase and colors in canonical `#RRGGBB`.
    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        if settings.max_concurrency == 0 {
            return Err(LocusError::Invalid(
                "max_concurrency must be at least 1".into(),
            ));
        }
        if let Some(limit) = settings.daily_cost_limit_usd
            && (!limit.is_finite() || limit < 0.0)
        {
            return Err(LocusError::Invalid(format!(
                "daily_cost_limit_usd must be zero or more, got {limit}"
            )));
        }
        // JSON turns NaN and infinity into null, which would make the whole row unreadable.
        for (name, size) in [
            ("left_sidebar_width", settings.left_sidebar_width),
            ("right_sidebar_width", settings.right_sidebar_width),
            ("flags_pane_height", settings.flags_pane_height),
        ] {
            if !size.is_finite() || size < 0.0 {
                return Err(LocusError::Invalid(format!(
                    "{name} must be zero or more, got {size}"
                )));
            }
        }
        if settings.appearance.translucency > 100 {
            return Err(LocusError::Invalid(format!(
                "appearance.translucency must be 0..=100, got {}",
                settings.appearance.translucency
            )));
        }
        if settings.appearance.grain > 100 {
            return Err(LocusError::Invalid(format!(
                "appearance.grain must be 0..=100, got {}",
                settings.appearance.grain
            )));
        }
        let surface = match settings.appearance.surface.as_deref() {
            Some(raw) => Some(normalize_hex_color(raw).ok_or_else(|| {
                LocusError::Invalid(format!("appearance.surface must be #RRGGBB, got {raw:?}"))
            })?),
            None => None,
        };
        let accent = match settings.appearance.accent.as_deref() {
            Some(raw) => Some(normalize_hex_color(raw).ok_or_else(|| {
                LocusError::Invalid(format!("appearance.accent must be #RRGGBB, got {raw:?}"))
            })?),
            None => None,
        };
        let reasoning_effort = settings
            .reasoning_effort
            .as_deref()
            .map(str::to_ascii_lowercase);
        if let Some(effort) = reasoning_effort.as_deref()
            && !matches!(effort, "low" | "medium" | "high" | "max")
        {
            return Err(LocusError::Invalid(format!(
                "reasoning_effort must be low, medium, high or max, got {effort:?}"
            )));
        }
        let secondary_reasoning_effort = settings
            .secondary_reasoning_effort
            .as_deref()
            .map(str::to_ascii_lowercase);
        if let Some(effort) = secondary_reasoning_effort.as_deref()
            && !matches!(effort, "low" | "medium" | "high" | "max")
        {
            return Err(LocusError::Invalid(format!(
                "secondary_reasoning_effort must be low, medium, high or max, got {effort:?}"
            )));
        }
        let mut row = AppSettings {
            reasoning_effort,
            secondary_reasoning_effort,
            local_idle_minutes: sanitize_local_idle_minutes(settings.local_idle_minutes),
            ..settings.clone()
        };
        row.library_folder = trimmed_folder(row.library_folder.as_deref());
        row.appearance.surface = surface;
        row.appearance.accent = accent;
        row.appearance.text_scale_pct = sanitize_text_scale_pct(row.appearance.text_scale_pct);
        self.lock_conn()?.execute(
            "INSERT INTO app_settings (id, settings_json, updated_at) VALUES (1, ?1, ?2)
             ON CONFLICT(id) DO UPDATE SET
                settings_json = excluded.settings_json,
                updated_at = excluded.updated_at",
            params![serde_json::to_string(&row)?, now_ts()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_folder_round_trips_and_blank_clears_it() {
        let store = LocusStore::open_in_memory().unwrap();
        assert_eq!(store.load_settings().unwrap().library_folder, None);
        for (saved, loaded) in [(" /tmp/Locus ", Some("/tmp/Locus")), ("  ", None)] {
            let settings = AppSettings {
                library_folder: Some(saved.into()),
                ..Default::default()
            };
            store.save_settings(&settings).unwrap();
            assert_eq!(
                store.load_settings().unwrap().library_folder.as_deref(),
                loaded
            );
        }
    }

    fn supported(has_local_usage: bool) -> LocalMigrationFacts {
        LocalMigrationFacts {
            builtin_supported: true,
            has_local_usage,
        }
    }

    fn unsupported(has_local_usage: bool) -> LocalMigrationFacts {
        LocalMigrationFacts {
            builtin_supported: false,
            has_local_usage,
        }
    }

    #[test]
    fn migration_no_row_uses_platform_default() {
        let store = LocusStore::open_in_memory().unwrap();
        let (loaded, existed) = store.load_settings_with_presence().unwrap();
        assert!(!existed);
        assert_eq!(loaded.local_endpoint, LocalEndpointConfig::default());
        assert_eq!(loaded.local_schema, LOCAL_SCHEMA_VERSION);
        assert_eq!(loaded.local_idle_minutes, DEFAULT_LOCAL_IDLE_MINUTES);
        assert!(loaded.accepted_model_terms.is_empty());
    }

    #[test]
    fn migration_untouched_ollama_moves_to_built_in() {
        let raw = r#"{"primaryProvider":"claude","localEndpoint":{"kind":"ollama"}}"#;
        let loaded = load_settings_from_raw(raw, supported(false));
        assert_eq!(loaded.local_endpoint, LocalEndpointConfig::BuiltIn);
        assert_eq!(loaded.local_schema, 1);
    }

    #[test]
    fn migration_ollama_primary_stays_ollama() {
        let raw = r#"{"primaryProvider":"local","localEndpoint":{"kind":"ollama"}}"#;
        let loaded = load_settings_from_raw(raw, supported(false));
        assert_eq!(loaded.local_endpoint, LocalEndpointConfig::Ollama);
        assert_eq!(loaded.local_schema, 1);
    }

    #[test]
    fn migration_ollama_secondary_stays_ollama() {
        let raw = r#"{"primaryProvider":"claude","secondaryProvider":"local","localEndpoint":{"kind":"ollama"}}"#;
        let loaded = load_settings_from_raw(raw, supported(false));
        assert_eq!(loaded.local_endpoint, LocalEndpointConfig::Ollama);
        assert_eq!(loaded.local_schema, 1);
    }

    #[test]
    fn migration_ollama_with_past_usage_and_claude_primary_stays_ollama() {
        let raw = r#"{"primaryProvider":"claude","localEndpoint":{"kind":"ollama"}}"#;
        let loaded = load_settings_from_raw(raw, supported(true));
        assert_eq!(loaded.local_endpoint, LocalEndpointConfig::Ollama);
        assert_eq!(loaded.local_schema, 1);

        // Verify the SQLite connection query detects `usage_records.provider = 'local'`.
        let store = LocusStore::open_in_memory().unwrap();
        store
            .lock_conn()
            .unwrap()
            .execute(
                "INSERT INTO app_settings (id, settings_json, updated_at) VALUES (1, ?1, 0)",
                params![raw],
            )
            .unwrap();
        store
            .lock_conn()
            .unwrap()
            .execute(
                "INSERT INTO usage_records (id, provider, model, operation, input_tokens, output_tokens, duration_ms, created_at)
                 VALUES ('u1', 'local', 'qwen', 'screen', 10, 5, 100, 0)",
                [],
            )
            .unwrap();
        let (db_loaded, existed) = store.load_settings_with_presence().unwrap();
        assert!(existed);
        assert_eq!(db_loaded.local_endpoint, LocalEndpointConfig::Ollama);
        assert_eq!(db_loaded.local_schema, 1);
    }

    #[test]
    fn migration_lm_studio_and_custom_are_preserved() {
        let lm = load_settings_from_raw(
            r#"{"primaryProvider":"claude","localEndpoint":{"kind":"lm_studio"}}"#,
            supported(false),
        );
        assert_eq!(lm.local_endpoint, LocalEndpointConfig::LmStudio);
        assert_eq!(lm.local_schema, 1);

        let custom = load_settings_from_raw(
            r#"{"primaryProvider":"claude","localEndpoint":{"kind":"custom","base_url":"http://127.0.0.1:8080/v1","context_tokens":16384}}"#,
            supported(false),
        );
        assert_eq!(
            custom.local_endpoint,
            LocalEndpointConfig::Custom {
                base_url: "http://127.0.0.1:8080/v1".into(),
                context_tokens: Some(16_384),
            }
        );
        assert_eq!(custom.local_schema, 1);
    }

    #[test]
    fn migration_missing_local_endpoint_key() {
        let unused = load_settings_from_raw(r#"{"primaryProvider":"claude"}"#, supported(false));
        assert_eq!(unused.local_endpoint, LocalEndpointConfig::BuiltIn);
        assert_eq!(unused.local_schema, 1);

        let used = load_settings_from_raw(r#"{"primaryProvider":"local"}"#, supported(false));
        assert_eq!(used.local_endpoint, LocalEndpointConfig::Ollama);
        assert_eq!(used.local_schema, 1);

        let past_usage =
            load_settings_from_raw(r#"{"primaryProvider":"claude"}"#, supported(true));
        assert_eq!(past_usage.local_endpoint, LocalEndpointConfig::Ollama);
        assert_eq!(past_usage.local_schema, 1);
    }

    #[test]
    fn migration_unknown_endpoint_kind_falls_back_safely() {
        let raw = r#"{"primaryProvider":"codex","localEndpoint":{"kind":"future_server"}}"#;
        let loaded = load_settings_from_raw(raw, supported(false));
        assert_eq!(loaded.primary_provider, "codex");
        assert_eq!(loaded.local_endpoint, LocalEndpointConfig::BuiltIn);
        assert_eq!(loaded.local_schema, 1);

        let loaded_unsup = load_settings_from_raw(raw, unsupported(false));
        assert_eq!(loaded_unsup.primary_provider, "codex");
        assert_eq!(loaded_unsup.local_endpoint, LocalEndpointConfig::Ollama);
        assert_eq!(loaded_unsup.local_schema, 1);
    }

    #[test]
    fn migration_malformed_neighbour_field_still_migrates_local() {
        let raw = r#"{"primaryProvider":"claude","localEndpoint":{"kind":"ollama"},"maxConcurrency":"bad"}"#;
        let loaded = load_settings_from_raw(raw, supported(false));
        assert_eq!(loaded.local_endpoint, LocalEndpointConfig::BuiltIn);
        assert_eq!(loaded.max_concurrency, 2);
        assert_eq!(loaded.local_schema, 1);

        let kept = load_settings_from_raw(raw, supported(true));
        assert_eq!(kept.local_endpoint, LocalEndpointConfig::Ollama);
        assert_eq!(kept.max_concurrency, 2);
        assert_eq!(kept.local_schema, 1);
    }

    #[test]
    fn migration_second_load_after_save_respects_local_schema_marker() {
        let raw = r#"{"primaryProvider":"claude","localEndpoint":{"kind":"ollama"},"localSchema":1}"#;
        let loaded = load_settings_from_raw(raw, supported(false));
        // User explicitly switched back to Ollama after migration; do not override it.
        assert_eq!(loaded.local_endpoint, LocalEndpointConfig::Ollama);
        assert_eq!(loaded.local_schema, 1);

        let store = LocusStore::open_in_memory().unwrap();
        let settings = AppSettings {
            local_endpoint: LocalEndpointConfig::Ollama,
            local_idle_minutes: 15,
            accepted_model_terms: BTreeMap::from([("hai-def".into(), "2026-01".into())]),
            ..Default::default()
        };
        store.save_settings(&settings).unwrap();
        let (reloaded, existed) = store.load_settings_with_presence().unwrap();
        assert!(existed);
        assert_eq!(reloaded.local_endpoint, LocalEndpointConfig::Ollama);
        assert_eq!(reloaded.local_schema, 1);
        assert_eq!(reloaded.local_idle_minutes, 15);
        assert_eq!(
            reloaded.accepted_model_terms.get("hai-def").map(String::as_str),
            Some("2026-01")
        );
    }

    #[test]
    fn migration_unsupported_platform_keeps_ollama_and_downgrades_built_in() {
        let untouched = load_settings_from_raw(
            r#"{"primaryProvider":"claude","localEndpoint":{"kind":"ollama"}}"#,
            unsupported(false),
        );
        assert_eq!(untouched.local_endpoint, LocalEndpointConfig::Ollama);
        assert_eq!(untouched.local_schema, 1);

        let saved_builtin = load_settings_from_raw(
            r#"{"primaryProvider":"claude","localEndpoint":{"kind":"built_in"},"localSchema":1}"#,
            unsupported(false),
        );
        assert_eq!(saved_builtin.local_endpoint, LocalEndpointConfig::Ollama);
        assert_eq!(saved_builtin.local_schema, 1);
    }

    #[test]
    fn idle_minutes_sanitized_to_allowed_values() {
        for (raw, expected) in [(5, 5), (15, 15), (60, 60), (0, 5), (10, 5), (999, 5)] {
            let json = format!(r#"{{"localIdleMinutes":{raw}}}"#);
            assert_eq!(
                load_settings_from_raw(&json, supported(false)).local_idle_minutes,
                expected
            );
        }
    }

    #[test]
    fn rename_and_auto_format_defaults_and_explicit_overrides() {
        let missing = load_settings_from_raw(r#"{"primaryProvider":"claude"}"#, supported(false));
        assert!(missing.rename_managed_pdfs);
        assert_eq!(missing.auto_format_pdfs, AutoFormatMode::Offline);

        let explicit_false =
            load_settings_from_raw(r#"{"renameManagedPdfs":false}"#, supported(false));
        assert!(!explicit_false.rename_managed_pdfs);
        assert_eq!(explicit_false.auto_format_pdfs, AutoFormatMode::Offline);

        let invalid_mode = load_settings_from_raw(
            r#"{"autoFormatPdfs":"cloud","renameManagedPdfs":false}"#,
            supported(false),
        );
        assert!(!invalid_mode.rename_managed_pdfs);
        assert_eq!(invalid_mode.auto_format_pdfs, AutoFormatMode::Offline);

        let store = LocusStore::open_in_memory().unwrap();
        for mode in [
            AutoFormatMode::Off,
            AutoFormatMode::Offline,
            AutoFormatMode::Online,
        ] {
            let s = AppSettings {
                auto_format_pdfs: mode,
                rename_managed_pdfs: mode != AutoFormatMode::Off,
                ..AppSettings::default()
            };
            store.save_settings(&s).unwrap();
            let loaded = store.load_settings().unwrap();
            assert_eq!(loaded.auto_format_pdfs, mode);
            assert_eq!(loaded.rename_managed_pdfs, mode != AutoFormatMode::Off);
        }
    }
}
