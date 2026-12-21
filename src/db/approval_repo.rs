use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

use crate::db::now_utc_iso;
use crate::error::DbError;
use crate::types::{
    DuplicateReason, PendingApprovalView, QueueState, ResolvedByType, SpotifyAddState,
    SubmissionSource, SubmissionStatus, SubmitterPlatform,
};

/// Input payload for creating a pending duplicate approval record.
#[derive(Debug, Clone)]
pub struct NewApprovalEntry {
    pub history_id: i64,
    pub target_playlist_id: String,
    pub duplicate_reason: DuplicateReason,
    pub matched_history_id: Option<i64>,
    pub matched_track_id: String,
    pub matched_isrc: Option<String>,
    pub matched_title: String,
    pub matched_artist: String,
    pub similarity_score: Option<f64>,
}

/// Result returned when an atomic approval resolution succeeds.
#[derive(Debug, Clone)]
pub struct ResolvedApproval {
    pub approval_id: i64,
    pub history_id: i64,
    pub target_playlist_id: String,
    pub track_uri: String,
    pub queue_state: QueueState,
    pub discord_prompt_channel_id: Option<String>,
    pub discord_prompt_message_id: Option<String>,
}

fn map_pending_view(row: SqliteRow) -> Result<PendingApprovalView, DbError> {
    let reason_raw: String = row.try_get("duplicate_reason")?;
    let queue_raw: String = row.try_get("queue_state")?;
    let source_raw: String = row.try_get("source")?;

    Ok(PendingApprovalView {
        approval_id: row.try_get("approval_id")?,
        history_id: row.try_get("history_id")?,
        target_playlist_id: row.try_get("target_playlist_id")?,
        target_playlist_name: row.try_get("target_playlist_name")?,
        duplicate_reason: reason_raw.parse::<DuplicateReason>()?,
        matched_history_id: row.try_get("matched_history_id")?,
        matched_track_id: row.try_get("matched_track_id")?,
        matched_isrc: row.try_get("matched_isrc")?,
        matched_title: row.try_get("matched_title")?,
        matched_artist: row.try_get("matched_artist")?,
        similarity_score: row.try_get("similarity_score")?,
        discord_prompt_channel_id: row.try_get("discord_prompt_channel_id")?,
        discord_prompt_message_id: row.try_get("discord_prompt_message_id")?,
        queue_state: queue_raw.parse::<QueueState>()?,
        created_at: row.try_get("created_at")?,
        submitted_track_id: row.try_get("submitted_track_id")?,
        submitted_track_uri: row.try_get("submitted_track_uri")?,
        submitted_isrc: row.try_get("submitted_isrc")?,
        submitted_title: row.try_get("submitted_title")?,
        submitted_primary_artist: row.try_get("submitted_primary_artist")?,
        submitted_album_name: row.try_get("submitted_album_name")?,
        submitted_duration_ms: row.try_get("submitted_duration_ms")?,
        source: source_raw.parse::<SubmissionSource>()?,
        discord_channel_id: row.try_get("discord_channel_id")?,
        submitter_platform: row
            .try_get::<String, _>("submitter_platform")
            .unwrap_or_else(|_| "DISCORD".to_string())
            .parse::<SubmitterPlatform>()
            .unwrap_or(SubmitterPlatform::Discord),
        submitter_name: row.try_get("submitter_name").unwrap_or_default(),
        submitted_at: row.try_get("submitted_at")?,
    })
}

pub async fn enqueue_pending(pool: &SqlitePool, entry: &NewApprovalEntry) -> Result<i64, DbError> {
    let now = now_utc_iso();
    let res = sqlx::query(
        r#"
        INSERT INTO approval_queue (
            history_id,
            target_playlist_id,
            duplicate_reason,
            matched_history_id,
            matched_track_id,
            matched_isrc,
            matched_title,
            matched_artist,
            similarity_score,
            queue_state,
            created_at
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'PENDING', ?10)
        "#,
    )
    .bind(entry.history_id)
    .bind(&entry.target_playlist_id)
    .bind(entry.duplicate_reason.as_str())
    .bind(entry.matched_history_id)
    .bind(&entry.matched_track_id)
    .bind(entry.matched_isrc.as_deref())
    .bind(&entry.matched_title)
    .bind(&entry.matched_artist)
    .bind(entry.similarity_score)
    .bind(now)
    .execute(pool)
    .await?;

    Ok(res.last_insert_rowid())
}

pub async fn set_discord_prompt_message(
    pool: &SqlitePool,
    approval_id: i64,
    channel_id: &str,
    message_id: &str,
) -> Result<(), DbError> {
    sqlx::query(
        r#"
        UPDATE approval_queue
        SET discord_prompt_channel_id = ?1,
            discord_prompt_message_id = ?2
        WHERE id = ?3
        "#,
    )
    .bind(channel_id)
    .bind(message_id)
    .bind(approval_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn count_pending(pool: &SqlitePool) -> Result<u64, DbError> {
    let row = sqlx::query("SELECT COUNT(*) AS cnt FROM approval_queue WHERE queue_state = 'PENDING'")
        .fetch_one(pool)
        .await?;
    let cnt: i64 = row.try_get("cnt")?;
    Ok(cnt.max(0) as u64)
}

pub async fn list_pending(pool: &SqlitePool) -> Result<Vec<PendingApprovalView>, DbError> {
    let rows = sqlx::query(
        r#"
        SELECT
            aq.id AS approval_id,
            aq.history_id,
            aq.target_playlist_id,
            th.target_playlist_name,
            aq.duplicate_reason,
            aq.matched_history_id,
            aq.matched_track_id,
            aq.matched_isrc,
            aq.matched_title,
            aq.matched_artist,
            aq.similarity_score,
            aq.discord_prompt_channel_id,
            aq.discord_prompt_message_id,
            aq.queue_state,
            aq.created_at,
            th.track_id AS submitted_track_id,
            th.track_uri AS submitted_track_uri,
            th.isrc AS submitted_isrc,
            th.title AS submitted_title,
            th.primary_artist AS submitted_primary_artist,
            th.album_name AS submitted_album_name,
            th.duration_ms AS submitted_duration_ms,
            th.source,
            th.discord_channel_id,
            th.submitter_platform,
            th.submitter_name,
            th.submitted_at
        FROM approval_queue aq
        INNER JOIN track_history th ON th.id = aq.history_id
        WHERE aq.queue_state = 'PENDING'
        ORDER BY aq.created_at ASC, aq.id ASC
        "#,
    )
    .fetch_all(pool)
    .await?;

    rows.into_iter().map(map_pending_view).collect()
}

/// Atomically transition a `PENDING` approval entry to `APPROVED` or `REJECTED`.
///
/// Guarantees that concurrent clicks in the Windows UI and on Discord buttons cannot
/// double-add the same track: only the single caller whose `UPDATE ... WHERE queue_state = 'PENDING'`
/// modifies 1 row proceeds to call Spotify.
pub async fn resolve_approval_atomic(
    pool: &SqlitePool,
    approval_id: i64,
    approve: bool,
    resolved_by_type: ResolvedByType,
    resolved_by_discord_id: Option<&str>,
    resolution_note: Option<&str>,
) -> Result<ResolvedApproval, DbError> {
    resolve_approval_atomic_named(
        pool,
        approval_id,
        approve,
        resolved_by_type,
        resolved_by_discord_id,
        None,
        resolution_note,
    )
    .await
}

pub async fn resolve_approval_atomic_named(
    pool: &SqlitePool,
    approval_id: i64,
    approve: bool,
    resolved_by_type: ResolvedByType,
    resolved_by_discord_id: Option<&str>,
    resolved_by_name: Option<&str>,
    resolution_note: Option<&str>,
) -> Result<ResolvedApproval, DbError> {
    let target_queue_state = if approve {
        QueueState::Approved
    } else {
        QueueState::Rejected
    };
    let target_history_status = if approve {
        SubmissionStatus::Added
    } else {
        SubmissionStatus::Rejected
    };
    let target_add_state = if approve {
        SpotifyAddState::Queued
    } else {
        SpotifyAddState::NotAttempted
    };
    let now = now_utc_iso();

    let mut tx = pool.begin().await?;

    let updated = sqlx::query(
        r#"
        UPDATE approval_queue
        SET queue_state = ?1,
            resolved_by_type = ?2,
            resolved_by_discord_id = ?3,
            resolved_by_name = ?4,
            resolution_note = ?5,
            resolved_at = ?6
        WHERE id = ?7
          AND queue_state = 'PENDING'
        "#,
    )
    .bind(target_queue_state.as_str())
    .bind(resolved_by_type.as_str())
    .bind(resolved_by_discord_id)
    .bind(resolved_by_name)
    .bind(resolution_note)
    .bind(&now)
    .bind(approval_id)
    .execute(&mut *tx)
    .await?;

    if updated.rows_affected() == 0 {
        tx.rollback().await?;
        let exists = sqlx::query("SELECT id FROM approval_queue WHERE id = ?1")
            .bind(approval_id)
            .fetch_optional(pool)
            .await?;
        return if exists.is_some() {
            Err(DbError::AlreadyResolved(approval_id))
        } else {
            Err(DbError::NotFound(format!("approval_queue.id={approval_id}")))
        };
    }

    let info = sqlx::query(
        r#"
        SELECT
            aq.history_id,
            aq.target_playlist_id,
            aq.discord_prompt_channel_id,
            aq.discord_prompt_message_id,
            th.track_uri
        FROM approval_queue aq
        INNER JOIN track_history th ON th.id = aq.history_id
        WHERE aq.id = ?1
        "#,
    )
    .bind(approval_id)
    .fetch_one(&mut *tx)
    .await?;

    let history_id: i64 = info.try_get("history_id")?;
    let target_playlist_id: String = info.try_get("target_playlist_id")?;
    let track_uri: String = info.try_get("track_uri")?;
    let discord_prompt_channel_id: Option<String> = info.try_get("discord_prompt_channel_id")?;
    let discord_prompt_message_id: Option<String> = info.try_get("discord_prompt_message_id")?;

    sqlx::query(
        r#"
        UPDATE track_history
        SET status = ?1,
            spotify_add_state = ?2,
            approved_by_name = ?3,
            resolved_at = ?4
        WHERE id = ?5
        "#,
    )
    .bind(target_history_status.as_str())
    .bind(target_add_state.as_str())
    .bind(resolved_by_name)
    .bind(&now)
    .bind(history_id)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(ResolvedApproval {
        approval_id,
        history_id,
        target_playlist_id,
        track_uri,
        queue_state: target_queue_state,
        discord_prompt_channel_id,
        discord_prompt_message_id,
    })
}
