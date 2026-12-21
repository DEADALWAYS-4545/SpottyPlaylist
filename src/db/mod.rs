pub mod approval_repo;
pub mod cache_repo;
pub mod history_repo;
pub mod routing_repo;
pub mod settings_repo;
pub mod sync_repo;

use std::path::{Path, PathBuf};
use std::str::FromStr;

use chrono::Utc;
use directories::BaseDirs;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::SqlitePool;

use crate::error::DbError;

pub const APP_DIR_NAME: &str = "CommunityPlaylistManager";
pub const DB_FILE_NAME: &str = "playlist_history.db";

/// Return current UTC timestamp in ISO-8601 format (`RFC 3339`).
pub(crate) fn now_utc_iso() -> String {
    Utc::now().to_rfc3339()
}

/// Resolve the default local application data directory:
/// `%LOCALAPPDATA%\CommunityPlaylistManager` on Windows.
pub fn default_data_dir() -> Result<PathBuf, DbError> {
    let base = BaseDirs::new().ok_or(DbError::DataDirUnavailable)?;
    Ok(base.data_local_dir().join(APP_DIR_NAME))
}

/// Resolve the default SQLite path:
/// `%LOCALAPPDATA%\CommunityPlaylistManager\playlist_history.db`.
pub fn default_db_path() -> Result<PathBuf, DbError> {
    Ok(default_data_dir()?.join(DB_FILE_NAME))
}

/// Validate that a Discord snowflake ID parses cleanly as `u64`.
pub(crate) fn parse_snowflake(raw: &str) -> Result<u64, DbError> {
    raw.trim()
        .parse::<u64>()
        .map_err(|_| DbError::InvalidSnowflake(raw.to_string()))
}

/// Open (or create) the SQLite database at `path`, apply WAL/FK/busy_timeout pragmas,
/// and run embedded migrations from `migrations/`.
pub async fn open_database(path: &Path) -> Result<SqlitePool, DbError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| {
                DbError::Sqlx(sqlx::Error::Io(e))
            })?;
        }
    }

    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(std::time::Duration::from_secs(5));

    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(options)
        .await?;

    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

/// Open an isolated in-memory SQLite database with migrations applied (for tests).
pub async fn open_in_memory() -> Result<SqlitePool, DbError> {
    let options = SqliteConnectOptions::from_str("sqlite::memory:")?
        .foreign_keys(true)
        .busy_timeout(std::time::Duration::from_secs(5));

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?;

    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

/// Request a passive WAL checkpoint prior to clean shutdown.
pub async fn checkpoint_wal(pool: &SqlitePool) -> Result<(), DbError> {
    sqlx::query("PRAGMA wal_checkpoint(PASSIVE);")
        .execute(pool)
        .await?;
    Ok(())
}
