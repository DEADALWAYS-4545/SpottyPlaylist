use sqlx::{Row, SqlitePool};

use crate::error::DbError;
use crate::types::{CachedPlaylist, CachedPlaylistItem};

pub async fn upsert_playlists(
    pool: &SqlitePool,
    playlists: &[CachedPlaylist],
) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    for pl in playlists {
        sqlx::query(
            r#"
            INSERT INTO playlist_cache (
                playlist_id, name, description, is_public, item_count, snapshot_id, last_synced_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(playlist_id) DO UPDATE SET
                name = excluded.name,
                description = excluded.description,
                is_public = excluded.is_public,
                item_count = excluded.item_count,
                snapshot_id = excluded.snapshot_id,
                last_synced_at = excluded.last_synced_at
            "#,
        )
        .bind(&pl.playlist_id)
        .bind(&pl.name)
        .bind(&pl.description)
        .bind(if pl.is_public { 1_i64 } else { 0_i64 })
        .bind(pl.item_count)
        .bind(pl.snapshot_id.as_deref())
        .bind(&pl.last_synced_at)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn list_playlists(pool: &SqlitePool) -> Result<Vec<CachedPlaylist>, DbError> {
    let rows = sqlx::query("SELECT * FROM playlist_cache ORDER BY LOWER(name) ASC")
        .fetch_all(pool)
        .await?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let is_public: i64 = row.try_get("is_public")?;
        out.push(CachedPlaylist {
            playlist_id: row.try_get("playlist_id")?,
            name: row.try_get("name")?,
            description: row.try_get("description")?,
            is_public: is_public == 1,
            item_count: row.try_get("item_count")?,
            snapshot_id: row.try_get("snapshot_id")?,
            last_synced_at: row.try_get("last_synced_at")?,
        });
    }
    Ok(out)
}

/// Replace all cached items for a single playlist inside one atomic transaction.
pub async fn replace_playlist_items(
    pool: &SqlitePool,
    playlist_id: &str,
    items: &[CachedPlaylistItem],
) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM playlist_items_cache WHERE playlist_id = ?1")
        .bind(playlist_id)
        .execute(&mut *tx)
        .await?;

    for item in items {
        sqlx::query(
            r#"
            INSERT OR REPLACE INTO playlist_items_cache (
                playlist_id, track_id, isrc, title, primary_artist,
                normalized_title_artist, added_at, synced_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            "#,
        )
        .bind(playlist_id)
        .bind(&item.track_id)
        .bind(item.isrc.as_deref())
        .bind(&item.title)
        .bind(&item.primary_artist)
        .bind(&item.normalized_title_artist)
        .bind(item.added_at.as_deref())
        .bind(&item.synced_at)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    Ok(())
}

pub async fn find_item_by_track_id(
    pool: &SqlitePool,
    playlist_id: &str,
    track_id: &str,
) -> Result<Option<CachedPlaylistItem>, DbError> {
    let row = sqlx::query(
        "SELECT * FROM playlist_items_cache WHERE playlist_id = ?1 AND track_id = ?2 LIMIT 1",
    )
    .bind(playlist_id)
    .bind(track_id)
    .fetch_optional(pool)
    .await?;

    match row {
        None => Ok(None),
        Some(r) => Ok(Some(CachedPlaylistItem {
            playlist_id: r.try_get("playlist_id")?,
            track_id: r.try_get("track_id")?,
            isrc: r.try_get("isrc")?,
            title: r.try_get("title")?,
            primary_artist: r.try_get("primary_artist")?,
            normalized_title_artist: r.try_get("normalized_title_artist")?,
            added_at: r.try_get("added_at")?,
            synced_at: r.try_get("synced_at")?,
        })),
    }
}

pub async fn find_item_by_isrc(
    pool: &SqlitePool,
    playlist_id: &str,
    isrc: &str,
) -> Result<Option<CachedPlaylistItem>, DbError> {
    let row = sqlx::query(
        "SELECT * FROM playlist_items_cache WHERE playlist_id = ?1 AND UPPER(isrc) = UPPER(?2) LIMIT 1",
    )
    .bind(playlist_id)
    .bind(isrc.trim())
    .fetch_optional(pool)
    .await?;

    match row {
        None => Ok(None),
        Some(r) => Ok(Some(CachedPlaylistItem {
            playlist_id: r.try_get("playlist_id")?,
            track_id: r.try_get("track_id")?,
            isrc: r.try_get("isrc")?,
            title: r.try_get("title")?,
            primary_artist: r.try_get("primary_artist")?,
            normalized_title_artist: r.try_get("normalized_title_artist")?,
            added_at: r.try_get("added_at")?,
            synced_at: r.try_get("synced_at")?,
        })),
    }
}

pub async fn find_item_by_normalized_key(
    pool: &SqlitePool,
    playlist_id: &str,
    normalized_key: &str,
) -> Result<Option<CachedPlaylistItem>, DbError> {
    let row = sqlx::query(
        "SELECT * FROM playlist_items_cache WHERE playlist_id = ?1 AND normalized_title_artist = ?2 LIMIT 1",
    )
    .bind(playlist_id)
    .bind(normalized_key)
    .fetch_optional(pool)
    .await?;

    match row {
        None => Ok(None),
        Some(r) => Ok(Some(CachedPlaylistItem {
            playlist_id: r.try_get("playlist_id")?,
            track_id: r.try_get("track_id")?,
            isrc: r.try_get("isrc")?,
            title: r.try_get("title")?,
            primary_artist: r.try_get("primary_artist")?,
            normalized_title_artist: r.try_get("normalized_title_artist")?,
            added_at: r.try_get("added_at")?,
            synced_at: r.try_get("synced_at")?,
        })),
    }
}

/// List all cached items for a single playlist (used by `LENIENT` fuzzy dedup matching).
pub async fn list_items_for_playlist(
    pool: &SqlitePool,
    playlist_id: &str,
) -> Result<Vec<CachedPlaylistItem>, DbError> {
    let rows = sqlx::query("SELECT * FROM playlist_items_cache WHERE playlist_id = ?1")
        .bind(playlist_id)
        .fetch_all(pool)
        .await?;

    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(CachedPlaylistItem {
            playlist_id: r.try_get("playlist_id")?,
            track_id: r.try_get("track_id")?,
            isrc: r.try_get("isrc")?,
            title: r.try_get("title")?,
            primary_artist: r.try_get("primary_artist")?,
            normalized_title_artist: r.try_get("normalized_title_artist")?,
            added_at: r.try_get("added_at")?,
            synced_at: r.try_get("synced_at")?,
        });
    }
    Ok(out)
}

/// Insert or refresh a single cached item (e.g., right after adding a track via Spotify `/items`).
/// Ensures `playlist_cache` parent row exists so the foreign key constraint always succeeds.
pub async fn upsert_playlist_item(
    pool: &SqlitePool,
    playlist_name: &str,
    item: &CachedPlaylistItem,
) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        r#"
        INSERT OR IGNORE INTO playlist_cache (
            playlist_id, name, description, is_public, item_count, snapshot_id, last_synced_at
        )
        VALUES (?1, ?2, '', 0, 0, NULL, ?3)
        "#,
    )
    .bind(&item.playlist_id)
    .bind(playlist_name)
    .bind(&item.synced_at)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r#"
        INSERT OR REPLACE INTO playlist_items_cache (
            playlist_id, track_id, isrc, title, primary_artist,
            normalized_title_artist, added_at, synced_at
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
        "#,
    )
    .bind(&item.playlist_id)
    .bind(&item.track_id)
    .bind(item.isrc.as_deref())
    .bind(&item.title)
    .bind(&item.primary_artist)
    .bind(&item.normalized_title_artist)
    .bind(item.added_at.as_deref())
    .bind(&item.synced_at)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
