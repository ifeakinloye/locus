use thiserror::Error;

#[derive(Debug, Error)]
pub enum LocusError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("CSV error: {0}")]
    Csv(#[from] csv::Error),
    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },
    #[error("database connection lock poisoned")]
    LockPoisoned,
    #[error("invalid data: {0}")]
    Invalid(String),
    #[error("database appears corrupt: {0}")]
    CorruptDatabase(String),
}

pub fn is_corrupt_db_error(err: &LocusError) -> bool {
    matches!(err, LocusError::CorruptDatabase(_))
        || matches!(
            err,
            LocusError::Sqlite(rusqlite::Error::SqliteFailure(e, _))
                if matches!(
                    e.code,
                    rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase
                )
        )
}

pub type Result<T> = std::result::Result<T, LocusError>;
