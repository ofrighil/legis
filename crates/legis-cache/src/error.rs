use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Legis(#[from] legis::error::Error),
    #[error("database error")]
    Db(#[from] rusqlite::Error),
    #[error("database schema version {found} is newer than this legis knows ({known})")]
    SchemaTooNew { found: u32, known: u32 },
    #[error("corrupt database: {table} {key}: {detail}")]
    Corrupt {
        table: &'static str,
        key: String,
        detail: String,
    },
    #[error("no cache at {} (run once without --offline)", path.display())]
    NoDatabase { path: PathBuf },
    #[error("not cached: {what} (run without --offline)")]
    NotFound { what: String },
    #[error("refresh needs the network")]
    Offline,
}

pub type Result<T> = std::result::Result<T, Error>;
