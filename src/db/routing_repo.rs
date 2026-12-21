use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

use crate::db::{now_utc_iso, parse_snowflake};
use crate::error::DbError;
use crate::types::{NewRoutingRule, RoutingMode, RoutingRule};

fn map_routing_rule(row: SqliteRow) -> Result<RoutingRule, DbError> {
    let mode_raw: String = row.try_get("rule_mode")?;
    let is_fallback: i64 = row.try_get("is_fallback")?;
    let enabled: i64 = row.try_get("enabled")?;

    Ok(RoutingRule {
        id: row.try_get("id")?,
        discord_guild_id: row.try_get("discord_guild_id")?,
        discord_channel_id: row.try_get("discord_channel_id")?,
        discord_channel_name: row.try_get("discord_channel_name")?,
        rule_mode: mode_raw.parse::<RoutingMode>()?,
        prefix: row.try_get("prefix")?,
        is_fallback: is_fallback == 1,
        target_playlist_id: row.try_get("target_playlist_id")?,
        target_playlist_name: row.try_get("target_playlist_name")?,
        priority: row.try_get("priority")?,
        enabled: enabled == 1,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub async fn insert_rule(pool: &SqlitePool, rule: &NewRoutingRule) -> Result<i64, DbError> {
    parse_snowflake(&rule.discord_channel_id)?;
    if let Some(guild_id) = rule.discord_guild_id.as_deref() {
        if !guild_id.trim().is_empty() {
            parse_snowflake(guild_id)?;
        }
    }

    let now = now_utc_iso();
    let res = sqlx::query(
        r#"
        INSERT INTO routing_rules (
            discord_guild_id,
            discord_channel_id,
            discord_channel_name,
            rule_mode,
            prefix,
            is_fallback,
            target_playlist_id,
            target_playlist_name,
            priority,
            enabled,
            created_at,
            updated_at
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)
        "#,
    )
    .bind(rule.discord_guild_id.as_deref())
    .bind(rule.discord_channel_id.trim())
    .bind(&rule.discord_channel_name)
    .bind(rule.rule_mode.as_str())
    .bind(rule.prefix.as_deref().map(str::trim))
    .bind(if rule.is_fallback { 1_i64 } else { 0_i64 })
    .bind(rule.target_playlist_id.trim())
    .bind(&rule.target_playlist_name)
    .bind(rule.priority)
    .bind(if rule.enabled { 1_i64 } else { 0_i64 })
    .bind(now)
    .execute(pool)
    .await?;

    Ok(res.last_insert_rowid())
}

pub async fn update_rule(pool: &SqlitePool, id: i64, rule: &NewRoutingRule) -> Result<(), DbError> {
    parse_snowflake(&rule.discord_channel_id)?;
    let now = now_utc_iso();
    let res = sqlx::query(
        r#"
        UPDATE routing_rules
        SET discord_guild_id = ?1,
            discord_channel_id = ?2,
            discord_channel_name = ?3,
            rule_mode = ?4,
            prefix = ?5,
            is_fallback = ?6,
            target_playlist_id = ?7,
            target_playlist_name = ?8,
            priority = ?9,
            enabled = ?10,
            updated_at = ?11
        WHERE id = ?12
        "#,
    )
    .bind(rule.discord_guild_id.as_deref())
    .bind(rule.discord_channel_id.trim())
    .bind(&rule.discord_channel_name)
    .bind(rule.rule_mode.as_str())
    .bind(rule.prefix.as_deref().map(str::trim))
    .bind(if rule.is_fallback { 1_i64 } else { 0_i64 })
    .bind(rule.target_playlist_id.trim())
    .bind(&rule.target_playlist_name)
    .bind(rule.priority)
    .bind(if rule.enabled { 1_i64 } else { 0_i64 })
    .bind(now)
    .bind(id)
    .execute(pool)
    .await?;

    if res.rows_affected() == 0 {
        return Err(DbError::NotFound(format!("routing_rules.id={id}")));
    }
    Ok(())
}

pub async fn delete_rule(pool: &SqlitePool, id: i64) -> Result<(), DbError> {
    sqlx::query("DELETE FROM routing_rules WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn list_all(pool: &SqlitePool) -> Result<Vec<RoutingRule>, DbError> {
    let rows = sqlx::query(
        "SELECT * FROM routing_rules ORDER BY discord_channel_id ASC, priority ASC, id ASC",
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(map_routing_rule).collect()
}

pub async fn list_enabled_for_channel(
    pool: &SqlitePool,
    discord_channel_id: &str,
) -> Result<Vec<RoutingRule>, DbError> {
    let rows = sqlx::query(
        r#"
        SELECT * FROM routing_rules
        WHERE discord_channel_id = ?1 AND enabled = 1
        ORDER BY priority ASC, id ASC
        "#,
    )
    .bind(discord_channel_id.trim())
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(map_routing_rule).collect()
}

pub async fn list_enabled_channel_ids(pool: &SqlitePool) -> Result<Vec<String>, DbError> {
    let rows = sqlx::query(
        "SELECT DISTINCT discord_channel_id FROM routing_rules WHERE enabled = 1 ORDER BY discord_channel_id ASC",
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|r| r.try_get::<String, _>("discord_channel_id").map_err(DbError::from))
        .collect()
}
