use sqlx::{Row, SqlitePool};

use crate::db::{now_utc_iso, parse_snowflake};
use crate::error::DbError;
use crate::types::ChannelSyncState;

pub async fn get_channel_state(
    pool: &SqlitePool,
    discord_channel_id: &str,
) -> Result<Option<ChannelSyncState>, DbError> {
    let row = sqlx::query("SELECT * FROM channel_sync_state WHERE discord_channel_id = ?1")
        .bind(discord_channel_id.trim())
        .fetch_optional(pool)
        .await?;

    let Some(row) = row else {
        return Ok(None);
    };

    Ok(Some(ChannelSyncState {
        discord_channel_id: row.try_get("discord_channel_id")?,
        discord_guild_id: row.try_get("discord_guild_id")?,
        discord_channel_name: row.try_get("discord_channel_name")?,
        last_processed_message_id: row.try_get("last_processed_message_id")?,
        last_catchup_at: row.try_get("last_catchup_at")?,
        last_live_message_at: row.try_get("last_live_message_at")?,
        last_error: row.try_get("last_error")?,
        updated_at: row.try_get("updated_at")?,
    }))
}

/// Advance `last_processed_message_id` monotonically using numeric `u64` snowflake comparison.
/// Returns `true` if the cursor moved forward, or `false` if `candidate_message_id` was older/equal.
pub async fn advance_cursor(
    pool: &SqlitePool,
    discord_channel_id: &str,
    discord_guild_id: Option<&str>,
    discord_channel_name: &str,
    candidate_message_id: &str,
    is_live: bool,
) -> Result<bool, DbError> {
    parse_snowflake(discord_channel_id)?;
    let candidate_u64 = parse_snowflake(candidate_message_id)?;
    let now = now_utc_iso();

    let mut tx = pool.begin().await?;
    let existing = sqlx::query(
        "SELECT last_processed_message_id FROM channel_sync_state WHERE discord_channel_id = ?1",
    )
    .bind(discord_channel_id.trim())
    .fetch_optional(&mut *tx)
    .await?;

    let should_advance = match existing {
        None => true,
        Some(row) => {
            let current: Option<String> = row.try_get("last_processed_message_id")?;
            match current {
                None => true,
                Some(cur_str) => candidate_u64 > parse_snowflake(&cur_str)?,
            }
        }
    };

    if should_advance {
        let live_ts = if is_live { Some(now.clone()) } else { None };
        sqlx::query(
            r#"
            INSERT INTO channel_sync_state (
                discord_channel_id,
                discord_guild_id,
                discord_channel_name,
                last_processed_message_id,
                last_live_message_at,
                last_error,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6)
            ON CONFLICT(discord_channel_id) DO UPDATE SET
                discord_guild_id = COALESCE(excluded.discord_guild_id, channel_sync_state.discord_guild_id),
                discord_channel_name = CASE
                    WHEN excluded.discord_channel_name != '' THEN excluded.discord_channel_name
                    ELSE channel_sync_state.discord_channel_name
                END,
                last_processed_message_id = excluded.last_processed_message_id,
                last_live_message_at = COALESCE(excluded.last_live_message_at, channel_sync_state.last_live_message_at),
                last_error = NULL,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(discord_channel_id.trim())
        .bind(discord_guild_id)
        .bind(discord_channel_name)
        .bind(candidate_message_id.trim())
        .bind(live_ts)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    Ok(should_advance)
}

pub async fn mark_catchup_completed(
    pool: &SqlitePool,
    discord_channel_id: &str,
) -> Result<(), DbError> {
    parse_snowflake(discord_channel_id)?;
    let now = now_utc_iso();
    sqlx::query(
        r#"
        INSERT INTO channel_sync_state (discord_channel_id, last_catchup_at, last_error, updated_at)
        VALUES (?1, ?2, NULL, ?2)
        ON CONFLICT(discord_channel_id) DO UPDATE SET
            last_catchup_at = excluded.last_catchup_at,
            last_error = NULL,
            updated_at = excluded.updated_at
        "#,
    )
    .bind(discord_channel_id.trim())
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn record_channel_error(
    pool: &SqlitePool,
    discord_channel_id: &str,
    error_message: &str,
) -> Result<(), DbError> {
    parse_snowflake(discord_channel_id)?;
    let now = now_utc_iso();
    sqlx::query(
        r#"
        INSERT INTO channel_sync_state (discord_channel_id, last_error, updated_at)
        VALUES (?1, ?2, ?3)
        ON CONFLICT(discord_channel_id) DO UPDATE SET
            last_error = excluded.last_error,
            updated_at = excluded.updated_at
        "#,
    )
    .bind(discord_channel_id.trim())
    .bind(error_message)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn list_all_channel_states(pool: &SqlitePool) -> Result<Vec<ChannelSyncState>, DbError> {
    let rows = sqlx::query("SELECT * FROM channel_sync_state ORDER BY discord_channel_id ASC")
        .fetch_all(pool)
        .await?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(ChannelSyncState {
            discord_channel_id: row.try_get("discord_channel_id")?,
            discord_guild_id: row.try_get("discord_guild_id")?,
            discord_channel_name: row.try_get("discord_channel_name")?,
            last_processed_message_id: row.try_get("last_processed_message_id")?,
            last_catchup_at: row.try_get("last_catchup_at")?,
            last_live_message_at: row.try_get("last_live_message_at")?,
            last_error: row.try_get("last_error")?,
            updated_at: row.try_get("updated_at")?,
        });
    }
    Ok(out)
}
