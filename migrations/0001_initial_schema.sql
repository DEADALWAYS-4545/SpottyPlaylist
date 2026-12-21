-- Community Playlist Manager — Initial SQLite Schema
-- Pragmas (WAL, foreign_keys, busy_timeout) are applied on connection pool creation.

CREATE TABLE IF NOT EXISTS settings (
    key         TEXT PRIMARY KEY NOT NULL,
    value       TEXT NOT NULL,
    is_secret   INTEGER NOT NULL DEFAULT 0 CHECK (is_secret IN (0, 1)),
    updated_at  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS routing_rules (
    id                    INTEGER PRIMARY KEY AUTOINCREMENT,
    discord_guild_id      TEXT,
    discord_channel_id    TEXT NOT NULL,
    discord_channel_name  TEXT NOT NULL DEFAULT '',
    rule_mode             TEXT NOT NULL CHECK (rule_mode IN ('ONE_TO_ONE', 'BROADCAST', 'PREFIX')),
    prefix                TEXT,
    is_fallback           INTEGER NOT NULL DEFAULT 0 CHECK (is_fallback IN (0, 1)),
    target_playlist_id    TEXT NOT NULL,
    target_playlist_name  TEXT NOT NULL DEFAULT '',
    priority              INTEGER NOT NULL DEFAULT 100,
    enabled               INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at            TEXT NOT NULL,
    updated_at            TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_routing_channel_enabled
    ON routing_rules (discord_channel_id, enabled, priority);

CREATE UNIQUE INDEX IF NOT EXISTS idx_routing_unique_prefix_target
    ON routing_rules (discord_channel_id, COALESCE(LOWER(prefix), ''), is_fallback, target_playlist_id);

CREATE TABLE IF NOT EXISTS channel_sync_state (
    discord_channel_id         TEXT PRIMARY KEY NOT NULL,
    discord_guild_id           TEXT,
    discord_channel_name       TEXT NOT NULL DEFAULT '',
    last_processed_message_id  TEXT,
    last_catchup_at            TEXT,
    last_live_message_at       TEXT,
    last_error                 TEXT,
    updated_at                 TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS track_history (
    id                      INTEGER PRIMARY KEY AUTOINCREMENT,
    discord_message_id      TEXT NOT NULL,
    discord_channel_id      TEXT NOT NULL,
    discord_guild_id        TEXT,
    discord_user_id         TEXT NOT NULL,
    raw_url                 TEXT NOT NULL,
    track_id                TEXT NOT NULL,
    track_uri               TEXT NOT NULL,
    isrc                    TEXT,
    title                   TEXT NOT NULL,
    primary_artist          TEXT NOT NULL,
    all_artists             TEXT NOT NULL,
    normalized_title_artist TEXT NOT NULL,
    album_name              TEXT NOT NULL DEFAULT '',
    duration_ms             INTEGER NOT NULL DEFAULT 0,
    target_playlist_id      TEXT NOT NULL,
    target_playlist_name    TEXT NOT NULL DEFAULT '',
    matched_rule_id         INTEGER REFERENCES routing_rules(id) ON DELETE SET NULL,
    matched_prefix          TEXT,
    status                  TEXT NOT NULL CHECK (status IN ('ADDED', 'PENDING_APPROVAL', 'REJECTED')),
    spotify_add_state       TEXT NOT NULL DEFAULT 'NOT_ATTEMPTED'
                            CHECK (spotify_add_state IN ('NOT_ATTEMPTED', 'QUEUED', 'SYNCED', 'FAILED')),
    source                  TEXT NOT NULL CHECK (source IN ('LIVE', 'CATCHUP')),
    last_error              TEXT,
    submitted_at            TEXT NOT NULL,
    resolved_at             TEXT
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_history_idempotency
    ON track_history (discord_message_id, track_id, target_playlist_id);

CREATE INDEX IF NOT EXISTS idx_history_dedup_track
    ON track_history (target_playlist_id, track_id, status);

CREATE INDEX IF NOT EXISTS idx_history_dedup_isrc
    ON track_history (target_playlist_id, isrc, status)
    WHERE isrc IS NOT NULL AND isrc != '';

CREATE INDEX IF NOT EXISTS idx_history_dedup_norm
    ON track_history (target_playlist_id, normalized_title_artist, status);

CREATE INDEX IF NOT EXISTS idx_history_submitted_at
    ON track_history (submitted_at DESC);

CREATE INDEX IF NOT EXISTS idx_history_status
    ON track_history (status, spotify_add_state);

CREATE INDEX IF NOT EXISTS idx_history_channel
    ON track_history (discord_channel_id, submitted_at DESC);

CREATE TABLE IF NOT EXISTS approval_queue (
    id                          INTEGER PRIMARY KEY AUTOINCREMENT,
    history_id                  INTEGER NOT NULL UNIQUE REFERENCES track_history(id) ON DELETE CASCADE,
    target_playlist_id          TEXT NOT NULL,
    duplicate_reason            TEXT NOT NULL CHECK (
                                    duplicate_reason IN ('EXACT_TRACK_ID', 'ISRC_MATCH', 'TITLE_ARTIST_MATCH')
                                ),
    matched_history_id          INTEGER REFERENCES track_history(id) ON DELETE SET NULL,
    matched_track_id            TEXT NOT NULL,
    matched_isrc                TEXT,
    matched_title               TEXT NOT NULL,
    matched_artist              TEXT NOT NULL,
    similarity_score            REAL,
    discord_prompt_channel_id   TEXT,
    discord_prompt_message_id   TEXT,
    queue_state                 TEXT NOT NULL DEFAULT 'PENDING'
                                CHECK (queue_state IN ('PENDING', 'APPROVED', 'REJECTED')),
    resolved_by_type            TEXT CHECK (resolved_by_type IN ('LOCAL_UI', 'DISCORD_BUTTON')),
    resolved_by_discord_id      TEXT,
    resolution_note             TEXT,
    created_at                  TEXT NOT NULL,
    resolved_at                 TEXT
);

CREATE INDEX IF NOT EXISTS idx_approval_pending
    ON approval_queue (queue_state, created_at ASC);

CREATE INDEX IF NOT EXISTS idx_approval_prompt_msg
    ON approval_queue (discord_prompt_message_id)
    WHERE discord_prompt_message_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS playlist_cache (
    playlist_id     TEXT PRIMARY KEY NOT NULL,
    name            TEXT NOT NULL,
    description     TEXT NOT NULL DEFAULT '',
    is_public       INTEGER NOT NULL DEFAULT 0 CHECK (is_public IN (0, 1)),
    item_count      INTEGER NOT NULL DEFAULT 0,
    snapshot_id     TEXT,
    last_synced_at  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS playlist_items_cache (
    playlist_id              TEXT NOT NULL REFERENCES playlist_cache(playlist_id) ON DELETE CASCADE,
    track_id                 TEXT NOT NULL,
    isrc                     TEXT,
    title                    TEXT NOT NULL,
    primary_artist           TEXT NOT NULL,
    normalized_title_artist  TEXT NOT NULL,
    added_at                 TEXT,
    synced_at                TEXT NOT NULL,
    PRIMARY KEY (playlist_id, track_id)
);

CREATE INDEX IF NOT EXISTS idx_playlist_items_isrc
    ON playlist_items_cache (playlist_id, isrc)
    WHERE isrc IS NOT NULL AND isrc != '';

CREATE INDEX IF NOT EXISTS idx_playlist_items_norm
    ON playlist_items_cache (playlist_id, normalized_title_artist);
