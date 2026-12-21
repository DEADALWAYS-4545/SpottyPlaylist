use sqlx::sqlite::SqliteRow;
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool};

use crate::error::DbError;
use crate::types::{
    HistoryFilterDto, NewTrackHistory, SpotifyAddState, SubmissionSource, SubmissionStatus,
    SubmitterPlatform, TrackHistoryEntry,
};

fn map_history_row(row: SqliteRow) -> Result<TrackHistoryEntry, DbError> {
    let all_artists_raw: String = row.try_get("all_artists")?;
    let all_artists: Vec<String> = serde_json::from_str(&all_artists_raw)?;
    let status_raw: String = row.try_get("status")?;
    let add_state_raw: String = row.try_get("spotify_add_state")?;
    let source_raw: String = row.try_get("source")?;
    let platform_raw: String = row
        .try_get("submitter_platform")
        .unwrap_or_else(|_| "DISCORD".to_string());
    let submitter_name: String = row.try_get("submitter_name").unwrap_or_default();
    let approved_by_name: Option<String> = row.try_get("approved_by_name").unwrap_or(None);

    Ok(TrackHistoryEntry {
        id: row.try_get("id")?,
        discord_message_id: row.try_get("discord_message_id")?,
        discord_channel_id: row.try_get("discord_channel_id")?,
        discord_guild_id: row.try_get("discord_guild_id")?,
        discord_user_id: row.try_get("discord_user_id")?,
        submitter_platform: platform_raw
            .parse::<SubmitterPlatform>()
            .unwrap_or(SubmitterPlatform::Discord),
        submitter_name,
        approved_by_name,
        raw_url: row.try_get("raw_url")?,
        track_id: row.try_get("track_id")?,
        track_uri: row.try_get("track_uri")?,
        isrc: row.try_get("isrc")?,
        title: row.try_get("title")?,
        primary_artist: row.try_get("primary_artist")?,
        all_artists,
        normalized_title_artist: row.try_get("normalized_title_artist")?,
        album_name: row.try_get("album_name")?,
        duration_ms: row.try_get("duration_ms")?,
        target_playlist_id: row.try_get("target_playlist_id")?,
        target_playlist_name: row.try_get("target_playlist_name")?,
        matched_rule_id: row.try_get("matched_rule_id")?,
        matched_prefix: row.try_get("matched_prefix")?,
        status: status_raw.parse::<SubmissionStatus>()?,
        spotify_add_state: add_state_raw.parse::<SpotifyAddState>()?,
        source: source_raw.parse::<SubmissionSource>()?,
        last_error: row.try_get("last_error")?,
        submitted_at: row.try_get("submitted_at")?,
        resolved_at: row.try_get("resolved_at")?,
    })
}

/// Insert a new submission idempotently.
/// Returns `Ok(Some(id))` if newly inserted, or `Ok(None)` if the
/// `(discord_message_id, track_id, target_playlist_id)` key already exists.
pub async fn insert_if_absent(
    pool: &SqlitePool,
    entry: &NewTrackHistory,
) -> Result<Option<i64>, DbError> {
    let all_artists_json = serde_json::to_string(&entry.all_artists)?;
    let res = sqlx::query(
        r#"
        INSERT OR IGNORE INTO track_history (
            discord_message_id,
            discord_channel_id,
            discord_guild_id,
            discord_user_id,
            submitter_platform,
            submitter_name,
            approved_by_name,
            raw_url,
            track_id,
            track_uri,
            isrc,
            title,
            primary_artist,
            all_artists,
            normalized_title_artist,
            album_name,
            duration_ms,
            target_playlist_id,
            target_playlist_name,
            matched_rule_id,
            matched_prefix,
            status,
            spotify_add_state,
            source,
            last_error,
            submitted_at,
            resolved_at
        )
        VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
            ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27
        )
        "#,
    )
    .bind(&entry.discord_message_id)
    .bind(&entry.discord_channel_id)
    .bind(entry.discord_guild_id.as_deref())
    .bind(&entry.discord_user_id)
    .bind(entry.submitter_platform.as_str())
    .bind(&entry.submitter_name)
    .bind(entry.approved_by_name.as_deref())
    .bind(&entry.raw_url)
    .bind(&entry.track_id)
    .bind(&entry.track_uri)
    .bind(entry.isrc.as_deref())
    .bind(&entry.title)
    .bind(&entry.primary_artist)
    .bind(all_artists_json)
    .bind(&entry.normalized_title_artist)
    .bind(&entry.album_name)
    .bind(entry.duration_ms)
    .bind(&entry.target_playlist_id)
    .bind(&entry.target_playlist_name)
    .bind(entry.matched_rule_id)
    .bind(entry.matched_prefix.as_deref())
    .bind(entry.status.as_str())
    .bind(entry.spotify_add_state.as_str())
    .bind(entry.source.as_str())
    .bind(entry.last_error.as_deref())
    .bind(&entry.submitted_at)
    .bind(entry.resolved_at.as_deref())
    .execute(pool)
    .await?;

    if res.rows_affected() == 0 {
        Ok(None)
    } else {
        Ok(Some(res.last_insert_rowid()))
    }
}

/// Update remote Spotify delivery state and optional error summary for a submission.
pub async fn update_spotify_add_state(
    pool: &SqlitePool,
    history_id: i64,
    state: SpotifyAddState,
    last_error: Option<&str>,
) -> Result<(), DbError> {
    let res = sqlx::query(
        "UPDATE track_history SET spotify_add_state = ?1, last_error = ?2 WHERE id = ?3",
    )
    .bind(state.as_str())
    .bind(last_error)
    .bind(history_id)
    .execute(pool)
    .await?;

    if res.rows_affected() == 0 {
        return Err(DbError::NotFound(format!("track_history.id={history_id}")));
    }
    Ok(())
}

pub async fn get_by_id(
    pool: &SqlitePool,
    history_id: i64,
) -> Result<Option<TrackHistoryEntry>, DbError> {
    let row = sqlx::query("SELECT * FROM track_history WHERE id = ?1")
        .bind(history_id)
        .fetch_optional(pool)
        .await?;
    row.map(map_history_row).transpose()
}

/// List recent history entries with simple pagination.
pub async fn list_recent(
    pool: &SqlitePool,
    limit: i64,
    offset: i64,
) -> Result<Vec<TrackHistoryEntry>, DbError> {
    let rows = sqlx::query(
        "SELECT * FROM track_history ORDER BY submitted_at DESC, id DESC LIMIT ?1 OFFSET ?2",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(map_history_row).collect()
}

/// Tier-1 dedup lookup: exact Spotify `track_id` in `target_playlist_id`.
pub async fn find_active_by_track_id(
    pool: &SqlitePool,
    target_playlist_id: &str,
    track_id: &str,
) -> Result<Option<TrackHistoryEntry>, DbError> {
    let row = sqlx::query(
        r#"
        SELECT * FROM track_history
        WHERE target_playlist_id = ?1
          AND track_id = ?2
          AND status IN ('ADDED', 'PENDING_APPROVAL')
        ORDER BY id ASC
        LIMIT 1
        "#,
    )
    .bind(target_playlist_id)
    .bind(track_id)
    .fetch_optional(pool)
    .await?;
    row.map(map_history_row).transpose()
}

/// Tier-2 dedup lookup: matching `ISRC` in `target_playlist_id` (case-insensitive).
pub async fn find_active_by_isrc(
    pool: &SqlitePool,
    target_playlist_id: &str,
    isrc: &str,
) -> Result<Option<TrackHistoryEntry>, DbError> {
    let row = sqlx::query(
        r#"
        SELECT * FROM track_history
        WHERE target_playlist_id = ?1
          AND UPPER(isrc) = UPPER(?2)
          AND status IN ('ADDED', 'PENDING_APPROVAL')
        ORDER BY id ASC
        LIMIT 1
        "#,
    )
    .bind(target_playlist_id)
    .bind(isrc.trim())
    .fetch_optional(pool)
    .await?;
    row.map(map_history_row).transpose()
}

/// Tier-3 dedup lookup: exact normalized `title::artist` key in `target_playlist_id`.
pub async fn find_active_by_normalized_key(
    pool: &SqlitePool,
    target_playlist_id: &str,
    normalized_key: &str,
) -> Result<Option<TrackHistoryEntry>, DbError> {
    let row = sqlx::query(
        r#"
        SELECT * FROM track_history
        WHERE target_playlist_id = ?1
          AND normalized_title_artist = ?2
          AND status IN ('ADDED', 'PENDING_APPROVAL')
        ORDER BY id ASC
        LIMIT 1
        "#,
    )
    .bind(target_playlist_id)
    .bind(normalized_key)
    .fetch_optional(pool)
    .await?;
    row.map(map_history_row).transpose()
}

/// List all active (`ADDED` or `PENDING_APPROVAL`) history rows for a playlist.
/// Used by `LENIENT` fuzzy similarity matching when exact keys do not match.
pub async fn list_active_for_playlist(
    pool: &SqlitePool,
    target_playlist_id: &str,
) -> Result<Vec<TrackHistoryEntry>, DbError> {
    let rows = sqlx::query(
        r#"
        SELECT * FROM track_history
        WHERE target_playlist_id = ?1
          AND status IN ('ADDED', 'PENDING_APPROVAL')
        ORDER BY id ASC
        "#,
    )
    .bind(target_playlist_id)
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(map_history_row).collect()
}

fn push_history_filters(qb: &mut QueryBuilder<'_, Sqlite>, filter: &HistoryFilterDto) {
    qb.push(" WHERE 1 = 1 ");

    let search = filter.search.trim();
    if !search.is_empty() {
        let pattern = format!("%{}%", search.to_lowercase());
        qb.push(" AND (LOWER(title) LIKE ")
            .push_bind(pattern.clone())
            .push(" OR LOWER(primary_artist) LIKE ")
            .push_bind(pattern.clone())
            .push(" OR LOWER(album_name) LIKE ")
            .push_bind(pattern.clone())
            .push(" OR LOWER(target_playlist_name) LIKE ")
            .push_bind(pattern.clone())
            .push(" OR LOWER(track_id) LIKE ")
            .push_bind(pattern.clone())
            .push(" OR LOWER(COALESCE(isrc, '')) LIKE ")
            .push_bind(pattern.clone())
            .push(" OR LOWER(submitter_name) LIKE ")
            .push_bind(pattern.clone())
            .push(" OR LOWER(COALESCE(approved_by_name, '')) LIKE ")
            .push_bind(pattern)
            .push(")");
    }
    if let Some(status) = filter.status {
        qb.push(" AND status = ").push_bind(status.as_str());
    }
    if let Some(source) = filter.source {
        qb.push(" AND source = ").push_bind(source.as_str());
    }
    if let Some(ref pid) = filter.target_playlist_id {
        if !pid.trim().is_empty() {
            qb.push(" AND target_playlist_id = ").push_bind(pid.trim().to_string());
        }
    }
    if let Some(ref cid) = filter.discord_channel_id {
        if !cid.trim().is_empty() {
            qb.push(" AND discord_channel_id = ").push_bind(cid.trim().to_string());
        }
    }
}

/// Query filtered history rows with pagination.
pub async fn list_filtered(
    pool: &SqlitePool,
    filter: &HistoryFilterDto,
    limit: i64,
    offset: i64,
) -> Result<Vec<TrackHistoryEntry>, DbError> {
    let mut qb: QueryBuilder<'_, Sqlite> = QueryBuilder::new("SELECT * FROM track_history");
    push_history_filters(&mut qb, filter);
    qb.push(" ORDER BY submitted_at DESC, id DESC LIMIT ")
        .push_bind(limit)
        .push(" OFFSET ")
        .push_bind(offset);
    let rows = qb.build().fetch_all(pool).await?;
    rows.into_iter().map(map_history_row).collect()
}

/// Query all matching history rows (used by CSV/JSON export).
pub async fn list_all_filtered(
    pool: &SqlitePool,
    filter: &HistoryFilterDto,
) -> Result<Vec<TrackHistoryEntry>, DbError> {
    let mut qb: QueryBuilder<'_, Sqlite> = QueryBuilder::new("SELECT * FROM track_history");
    push_history_filters(&mut qb, filter);
    qb.push(" ORDER BY submitted_at DESC, id DESC");
    let rows = qb.build().fetch_all(pool).await?;
    rows.into_iter().map(map_history_row).collect()
}

/// Count total history rows matching `filter`.
pub async fn count_filtered(
    pool: &SqlitePool,
    filter: &HistoryFilterDto,
) -> Result<i64, DbError> {
    let mut qb: QueryBuilder<'_, Sqlite> = QueryBuilder::new("SELECT COUNT(*) AS cnt FROM track_history");
    push_history_filters(&mut qb, filter);
    let row = qb.build().fetch_one(pool).await?;
    Ok(row.try_get("cnt")?)
}
