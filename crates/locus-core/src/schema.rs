use rusqlite::{Connection, Transaction, TransactionBehavior};

pub const CURRENT_SCHEMA_VERSION: i64 = 1;

pub const INIT_SCHEMA_SQL: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS projects (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    protocol_text TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS shared_calibration (
    project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    report TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS criteria (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL DEFAULT 'inclusion',
    approved INTEGER NOT NULL DEFAULT 0,
    options_json TEXT NOT NULL DEFAULT '[]'
);

CREATE INDEX IF NOT EXISTS idx_criteria_project_pos
    ON criteria(project_id, position ASC);

CREATE TABLE IF NOT EXISTS papers (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    file_path TEXT NOT NULL,
    page_count INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'unscreened',
    ai_suggestion TEXT,
    ai_reason TEXT,
    ai_primary_criterion_id TEXT,
    user_decision TEXT,
    user_exclusion_criterion_id TEXT,
    user_note TEXT,
    error_message TEXT,
    last_analyzed_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_papers_project_created
    ON papers(project_id, created_at ASC);

CREATE TABLE IF NOT EXISTS criterion_assessments (
    id TEXT PRIMARY KEY,
    paper_id TEXT NOT NULL REFERENCES papers(id) ON DELETE CASCADE,
    criterion_id TEXT NOT NULL REFERENCES criteria(id) ON DELETE CASCADE,
    verdict TEXT NOT NULL,
    note TEXT NOT NULL DEFAULT '',
    citations_json TEXT NOT NULL DEFAULT '[]',
    verified INTEGER NOT NULL DEFAULT 1,
    unverified_reason TEXT,
    matched_option TEXT,
    updated_at INTEGER NOT NULL,
    UNIQUE(paper_id, criterion_id)
);

CREATE INDEX IF NOT EXISTS idx_assessments_paper
    ON criterion_assessments(paper_id);

CREATE TABLE IF NOT EXISTS flags (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    polarity TEXT NOT NULL DEFAULT 'neutral',
    terms_json TEXT NOT NULL DEFAULT '[]',
    enabled INTEGER NOT NULL DEFAULT 1
);

CREATE INDEX IF NOT EXISTS idx_flags_project
    ON flags(project_id);

CREATE TABLE IF NOT EXISTS chat_messages (
    id TEXT PRIMARY KEY,
    paper_id TEXT NOT NULL REFERENCES papers(id) ON DELETE CASCADE,
    role TEXT NOT NULL,
    content TEXT NOT NULL,
    citations_json TEXT NOT NULL DEFAULT '[]',
    decision_proposal_json TEXT,
    provider TEXT,
    model TEXT,
    created_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_chat_messages_paper_created
    ON chat_messages(paper_id, created_at ASC);

CREATE TABLE IF NOT EXISTS app_prefs (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS screening_runs (
    id TEXT PRIMARY KEY,
    paper_id TEXT NOT NULL REFERENCES papers(id) ON DELETE CASCADE,
    screener_slot TEXT NOT NULL CHECK (screener_slot IN ('primary', 'secondary')),
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    suggested_decision TEXT NOT NULL,
    reason TEXT NOT NULL,
    primary_criterion_id TEXT,
    assessments_json TEXT NOT NULL,
    input_tokens INTEGER NOT NULL,
    output_tokens INTEGER NOT NULL,
    cost_usd REAL,
    duration_ms INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE(paper_id, screener_slot)
);

CREATE TABLE IF NOT EXISTS paper_ocr_pages (
    paper_id TEXT NOT NULL,
    page_index INTEGER NOT NULL,
    words_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (paper_id, page_index),
    FOREIGN KEY (paper_id) REFERENCES papers(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS app_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    settings_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

-- project_id and paper_id are not foreign keys: spend must survive deleting either one.
CREATE TABLE IF NOT EXISTS usage_records (
    id TEXT PRIMARY KEY,
    project_id TEXT,
    paper_id TEXT,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    operation TEXT NOT NULL,
    input_tokens INTEGER NOT NULL,
    output_tokens INTEGER NOT NULL,
    cost_usd REAL,
    duration_ms INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_usage_records_created
    ON usage_records(created_at);
"#;

struct AddedColumn {
    table: &'static str,
    column: &'static str,
    definition: &'static str,
    /// Fills existing rows, once, when the column is first added.
    backfill: Option<&'static str>,
}

const fn added(table: &'static str, column: &'static str, definition: &'static str) -> AddedColumn {
    AddedColumn {
        table,
        column,
        definition,
        backfill: None,
    }
}

/// Columns added to tables after their first release. New databases get them here too, so
/// there is one definition of each column.
const ADDED_COLUMNS: &[AddedColumn] = &[
    added(
        "criterion_assessments",
        "unverified",
        "INTEGER GENERATED ALWAYS AS (verified = 0) VIRTUAL",
    ),
    added("criterion_assessments", "verification_note", "TEXT"),
    added("projects", "symbol", "TEXT"),
    added("projects", "covidence_url", "TEXT"),
    added("projects", "folder_path", "TEXT"),
    added(
        "projects",
        "hide_ai_until_decided",
        "INTEGER NOT NULL DEFAULT 0",
    ),
    added("papers", "settled", "INTEGER NOT NULL DEFAULT 0"),
    added("papers", "pinned", "INTEGER NOT NULL DEFAULT 0"),
    added("papers", "authors_year", "TEXT"),
    added("papers", "full_title", "TEXT"),
    added("papers", "authors", "TEXT"),
    added("papers", "journal", "TEXT"),
    added("papers", "published_date", "TEXT"),
    added("papers", "original_file_name", "TEXT"),
    added("papers", "doi", "TEXT"),
    added("papers", "covidence_id", "TEXT"),
    added("papers", "abstract_text", "TEXT"),
    added("papers", "decision_updated_at", "TEXT"),
    AddedColumn {
        // The reviewer's manual order. Papers saved before it keep the order they were added.
        backfill: Some(
            "UPDATE papers SET position = (
                 SELECT COUNT(*) FROM papers AS earlier
                 WHERE earlier.project_id = papers.project_id
                   AND (earlier.created_at, earlier.rowid) < (papers.created_at, papers.rowid))",
        ),
        ..added("papers", "position", "INTEGER NOT NULL DEFAULT 0")
    },
    AddedColumn {
        // The app has always shown an exclusion saved without a criterion as having none.
        backfill: Some(
            "UPDATE papers SET exclusion_reason_cleared = 1
             WHERE user_decision = 'exclude' AND user_exclusion_criterion_id IS NULL",
        ),
        ..added(
            "papers",
            "exclusion_reason_cleared",
            "INTEGER NOT NULL DEFAULT 0",
        )
    },
    added("criteria", "updated_at", "INTEGER NOT NULL DEFAULT 0"),
    added("criteria", "options_json", "TEXT NOT NULL DEFAULT '[]'"),
    added("criterion_assessments", "matched_option", "TEXT"),
];

pub fn run_migrations(conn: &Connection) -> rusqlite::Result<()> {
    // Immediate, so a second process opening the same file waits instead of adding a column twice.
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    for added in ADDED_COLUMNS {
        let AddedColumn {
            table,
            column,
            definition,
            backfill,
        } = added;
        // table_xinfo, because table_info leaves out generated columns.
        let exists: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_xinfo(?1) WHERE name = ?2)",
            [table, column],
            |r| r.get(0),
        )?;
        if !exists {
            tx.execute_batch(&format!(
                "ALTER TABLE {table} ADD COLUMN {column} {definition};"
            ))?;
            if let Some(backfill) = backfill {
                tx.execute_batch(backfill)?;
            }
        }
    }
    tx.commit()
}
