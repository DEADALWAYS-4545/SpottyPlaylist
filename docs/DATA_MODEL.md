# Data Model — SpottyPlaylist

All application state, configuration, routing rules, sync cursors, submission history, and pending approvals are stored in a single open SQLite database:

```text
%LOCALAPPDATA%\CommunityPlaylistManager\playlist_history.db
```

Database connection pragmas applied on startup:

```sql
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;
PRAGMA synchronous = NORMAL;
PRAGMA busy_timeout = 5000;
```

Migrations live in `migrations/` and run automatically via `sqlx::migrate!()` on startup.

---

## 1. Entity Relationship Overview

```mermaid
erDiagram
    settings {
        TEXT key PK
        TEXT value
        INTEGER is_secret
        TEXT updated_at
    }

    routing_rules {
        INTEGER id PK
        TEXT discord_guild_id
        TEXT discord_channel_id
        TEXT discord_channel_name
        TEXT rule_mode
        TEXT prefix
        INTEGER is_fallback
        TEXT target_playlist_id
        TEXT target_playlist_name
        INTEGER priority
        INTEGER enabled
        TEXT created_at
        TEXT updated_at
    }

    channel_sync_state {
        TEXT discord_channel_id PK
        TEXT discord_guild_id
        TEXT discord_channel_name
        TEXT last_processed_message_id
        TEXT last_catchup_at
        TEXT last_live_message_at
        TEXT last_error
        TEXT updated_at
    }

    track_history {
        INTEGER id PK
        TEXT discord_message_id
        TEXT discord_channel_id
        TEXT discord_guild_id
        TEXT discord_user_id
        TEXT raw_url
        TEXT track_id
        TEXT track_uri
        TEXT isrc
        TEXT title
        TEXT primary_artist
        TEXT all_artists
        TEXT normalized_title_artist
        TEXT album_name
        INTEGER duration_ms
        TEXT target_playlist_id
        TEXT target_playlist_name
        INTEGER matched_rule_id FK
        TEXT matched_prefix
        TEXT status
        TEXT spotify_add_state
        TEXT source
        TEXT last_error
        TEXT submitted_at
        TEXT resolved_at
    }

    approval_queue {
        INTEGER id PK
        INTEGER history_id FK
        TEXT target_playlist_id
        TEXT duplicate_reason
        INTEGER matched_history_id FK
        TEXT matched_track_id
        TEXT matched_isrc
        TEXT matched_title
        TEXT matched_artist
        REAL similarity_score
        TEXT discord_prompt_channel_id
        TEXT discord_prompt_message_id
        TEXT queue_state
        TEXT resolved_by_type
        TEXT resolved_by_discord_id
        TEXT resolution_note
        TEXT created_at
        TEXT resolved_at
    }

    playlist_cache {
        TEXT playlist_id PK
        TEXT name
        TEXT description
        INTEGER is_public
        INTEGER item_count
        TEXT snapshot_id
        TEXT last_synced_at
    }

    playlist_items_cache {
        TEXT playlist_id PK
        TEXT track_id PK
        TEXT isrc
        TEXT title
        TEXT primary_artist
        TEXT normalized_title_artist
        TEXT added_at
        TEXT synced_at
    }

    routing_rules ||--o{ track_history : "matched_rule_id"
    track_history ||--o| approval_queue : "history_id"
    track_history ||--o{ approval_queue : "matched_history_id"
    playlist_cache ||--o{ playlist_items_cache : "playlist_id"
```

---

## 2. Table Definitions (SQL DDL)

### 2.1 `settings`
Stores all in-app configuration as key/value pairs (JSON-encoded for lists/objects, plain text for scalars). Eliminates manual config files and allows adding new settings cleanly without breaking existing tables.

```sql
CREATE TABLE IF NOT EXISTS settings (
    key         TEXT PRIMARY KEY NOT NULL,
    value       TEXT NOT NULL,
    is_secret   INTEGER NOT NULL DEFAULT 0 CHECK (is_secret IN (0, 1)),
    updated_at  TEXT NOT NULL -- ISO-8601 UTC
);
```

#### Canonical Settings Keys

| Key | Type / Format | Secret? | Default | Description |
| --- | --- | --- | --- | --- |
| `setup_completed` | `"true"` / `"false"` | No | `"false"` | Controls whether First-Run Setup Wizard opens |
| `spotify.client_id` | string | No | `""` | Spotify Developer App Client ID |
| `spotify.client_secret` | string | **Yes** | `""` | Spotify Developer App Client Secret |
| `spotify.refresh_token` | string | **Yes** | `""` | Host Spotify OAuth `refresh_token` (updated atomically on rotation) |
| `spotify.market` | ISO-3166-1 alpha-2 or `""` | No | `""` | Optional market parameter for `GET /v1/tracks/{id}` |
| `discord.bot_token` | string | **Yes** | `""` | Discord bot token |
| `discord.approver_user_ids` | JSON array of snowflake strings | No | `"[]"` | Discord user IDs allowed to click Approve/Reject buttons |
| `discord.auto_delete_message` | `"true"` / `"false"` | No | `"false"` | Delete user's Discord message after parsing & persisting |
| `discord.reply_to_submissions` | `"true"` / `"false"` | No | `"true"` | Send confirmation/duplicate replies in Discord |
| `discord.ignore_bot_messages` | `"true"` / `"false"` | No | `"true"` | Ignore messages from bots/webhooks |
| `discord.allow_multiple_links_per_message` | `"true"` / `"false"` | No | `"true"` | Process all Spotify track links in one message (up to 10) |
| `dedup.sensitivity` | `"STRICT"` / `"BALANCED"` / `"LENIENT"` | No | `"BALANCED"` | Controls Tier 1/2/3 matching & normalization aggressiveness |
| `dedup.check_live_playlist_cache` | `"true"` / `"false"` | No | `"true"` | Also check `playlist_items_cache` for tracks added outside Discord |
| `dedup.title_artist_fuzzy_threshold` | float string (`0.0`–`1.0`) | No | `"0.92"` | Used only in `LENIENT` mode for fuzzy `title + artist` similarity |
| `catchup.enabled_on_startup` | `"true"` / `"false"` | No | `"true"` | Automatically run `GetMessages::after` on startup/reconnect |
| `catchup.bootstrap_policy` | `"START_FROM_NOW"` / `"BACKFILL_LAST_N"` | No | `"START_FROM_NOW"` | Behavior when a channel has `last_processed_message_id IS NULL` |
| `catchup.bootstrap_backfill_limit` | integer string | No | `"50"` | Max messages scanned when `BACKFILL_LAST_N` is selected |
| `app.paused` | `"true"` / `"false"` | No | `"false"` | Global pause toggle for live ingestion & catch-up |
| `app.close_to_tray` | `"true"` / `"false"` | No | `"true"` | Minimize to Windows system tray on window close |
| `ui.theme` | `"DARK"` / `"LIGHT"` / `"HIGH_CONTRAST"` | No | `"DARK"` | Active color theme |
| `ui.zoom_percent` | integer string (`100`–`175`) | No | `"100"` | `egui` pixels-per-point zoom scale |
| `templates.track_added` | string | No | *(see `UI_AND_ACCESSIBILITY.md`)* | Bot reply when clean track is added |
| `templates.duplicate_flagged` | string | No | *(see `UI_AND_ACCESSIBILITY.md`)* | Bot reply when track enters approval queue |
| `templates.duplicate_approved` | string | No | *(see `UI_AND_ACCESSIBILITY.md`)* | Reply/prompt update when duplicate is approved |
| `templates.duplicate_rejected` | string | No | *(see `UI_AND_ACCESSIBILITY.md`)* | Reply/prompt update when duplicate is rejected |
| `templates.multi_playlist_summary` | string | No | *(see `UI_AND_ACCESSIBILITY.md`)* | Summary reply for Broadcast / multi-target messages |
| `templates.no_route_fallback` | string | No | *(see `UI_AND_ACCESSIBILITY.md`)* | Optional reply when a prefix has no match and no fallback |
| `templates.spotify_error` | string | No | *(see `UI_AND_ACCESSIBILITY.md`)* | Reply when Spotify add fails after retries |
| `templates.unauthorized_button` | string | No | *(see `UI_AND_ACCESSIBILITY.md`)* | Ephemeral reply when non-approver clicks Approve/Reject |

> **Security note on secrets:** In Phase 1, `is_secret = 1` keys are stored in SQLite inside the user's `%LOCALAPPDATA%` folder (OS user-account ACL protected) and **never logged** or included in plaintext config exports unless the user explicitly checks "Include secrets in backup." An optional Windows DPAPI encryption wrapper (`windows-sys` `CryptProtectData` / `CryptUnprotectData`) can encrypt `is_secret = 1` values at rest in Phase 3/4.

---

### 2.2 `routing_rules`
Each row maps a Discord channel (optionally filtered by a case-insensitive command prefix) to one Spotify target playlist. Multiple rows sharing the same `discord_channel_id` express:
- **1-to-1:** One `ONE_TO_ONE` row for a channel.
- **Broadcast / Mirror:** Multiple `BROADCAST` rows for the same channel (all enabled rows fire).
- **Tag / Prefix:** Multiple `PREFIX` rows (e.g., `!rock`, `!chill`) plus up to one row with `is_fallback = 1`.

```sql
CREATE TABLE IF NOT EXISTS routing_rules (
    id                    INTEGER PRIMARY KEY AUTOINCREMENT,
    discord_guild_id      TEXT,                             -- Optional display/filter scope
    discord_channel_id    TEXT NOT NULL,                    -- Discord snowflake
    discord_channel_name  TEXT NOT NULL DEFAULT '',         -- Cached UI label
    rule_mode             TEXT NOT NULL CHECK (rule_mode IN ('ONE_TO_ONE', 'BROADCAST', 'PREFIX')),
    prefix                TEXT,                             -- e.g. '!rock' (NULL unless rule_mode = 'PREFIX' and is_fallback = 0)
    is_fallback           INTEGER NOT NULL DEFAULT 0 CHECK (is_fallback IN (0, 1)),
    target_playlist_id    TEXT NOT NULL,                    -- Spotify playlist ID
    target_playlist_name  TEXT NOT NULL DEFAULT '',         -- Cached UI label
    priority              INTEGER NOT NULL DEFAULT 100,     -- Lower runs first
    enabled               INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at            TEXT NOT NULL,                    -- ISO-8601 UTC
    updated_at            TEXT NOT NULL                     -- ISO-8601 UTC
);

CREATE INDEX IF NOT EXISTS idx_routing_channel_enabled
    ON routing_rules (discord_channel_id, enabled, priority);

CREATE UNIQUE INDEX IF NOT EXISTS idx_routing_unique_prefix_target
    ON routing_rules (discord_channel_id, COALESCE(LOWER(prefix), ''), is_fallback, target_playlist_id);
```

---

### 2.3 `channel_sync_state`
Tracks the downtime catch-up watermark **per Discord channel**. Discord snowflake IDs are stored as `TEXT` (64-bit unsigned integers) and compared numerically as `u64` in Rust—never lexicographically—because snowflake string lengths can differ for older IDs.

```sql
CREATE TABLE IF NOT EXISTS channel_sync_state (
    discord_channel_id         TEXT PRIMARY KEY NOT NULL,
    discord_guild_id           TEXT,
    discord_channel_name       TEXT NOT NULL DEFAULT '',
    last_processed_message_id  TEXT,                        -- Highest snowflake processed; NULL before bootstrap
    last_catchup_at            TEXT,                        -- ISO-8601 UTC
    last_live_message_at       TEXT,                        -- ISO-8601 UTC
    last_error                 TEXT,
    updated_at                 TEXT NOT NULL                -- ISO-8601 UTC
);
```

---

### 2.4 `track_history`
Immutable-style audit log of every processed `(discord_message_id, track_id, target_playlist_id)` submission. Discord IDs remain strictly local and are never sent to Spotify.

```sql
CREATE TABLE IF NOT EXISTS track_history (
    id                      INTEGER PRIMARY KEY AUTOINCREMENT,
    discord_message_id      TEXT NOT NULL,
    discord_channel_id      TEXT NOT NULL,
    discord_guild_id        TEXT,
    discord_user_id         TEXT NOT NULL,                  -- Local audit/moderation only; never sent to Spotify
    raw_url                 TEXT NOT NULL,
    track_id                TEXT NOT NULL,                  -- Base-62 Spotify track ID
    track_uri               TEXT NOT NULL,                  -- spotify:track:<id>
    isrc                    TEXT,                           -- Nullable (graceful fallback if unavailable)
    title                   TEXT NOT NULL,
    primary_artist          TEXT NOT NULL,
    all_artists             TEXT NOT NULL,                  -- JSON array of artist names
    normalized_title_artist TEXT NOT NULL,                  -- Precomputed dedup key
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
    last_error              TEXT,                           -- Populated if spotify_add_state = 'FAILED'
    submitted_at            TEXT NOT NULL,                  -- ISO-8601 UTC (Discord message timestamp)
    resolved_at             TEXT                            -- ISO-8601 UTC (NULL while PENDING_APPROVAL)
);

-- Prevents duplicate processing across live/catch-up overlap or bot restarts.
CREATE UNIQUE INDEX IF NOT EXISTS idx_history_idempotency
    ON track_history (discord_message_id, track_id, target_playlist_id);

-- Fast per-playlist dedup lookups
CREATE INDEX IF NOT EXISTS idx_history_dedup_track
    ON track_history (target_playlist_id, track_id, status);

CREATE INDEX IF NOT EXISTS idx_history_dedup_isrc
    ON track_history (target_playlist_id, isrc, status)
    WHERE isrc IS NOT NULL AND isrc != '';

CREATE INDEX IF NOT EXISTS idx_history_dedup_norm
    ON track_history (target_playlist_id, normalized_title_artist, status);

-- Fast UI filtering & sorting
CREATE INDEX IF NOT EXISTS idx_history_submitted_at
    ON track_history (submitted_at DESC);

CREATE INDEX IF NOT EXISTS idx_history_status
    ON track_history (status, spotify_add_state);

CREATE INDEX IF NOT EXISTS idx_history_channel
    ON track_history (discord_channel_id, submitted_at DESC);
```

> **Note on `status` vs `spotify_add_state`:**
> - `status` represents the submission's **moderation/playlist lifecycle**: `ADDED`, `PENDING_APPROVAL`, or `REJECTED`.
> - `spotify_add_state` tracks **remote API delivery reliability**: `NOT_ATTEMPTED` (pending or rejected), `QUEUED` (in flight), `SYNCED` (confirmed 2xx from `POST /v1/playlists/{id}/items`), or `FAILED` (retries exhausted; retryable from the UI without losing the record).

---

### 2.5 `approval_queue`
Tracks suspected duplicates awaiting review via either the Windows UI or Discord interactive buttons.

```sql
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
    similarity_score            REAL,                       -- 1.0 for exact/ISRC/normalized match; 0.0-1.0 for fuzzy
    discord_prompt_channel_id   TEXT,                       -- Channel holding Approve/Reject button message
    discord_prompt_message_id   TEXT,                       -- Message ID edited/disabled upon resolution
    queue_state                 TEXT NOT NULL DEFAULT 'PENDING'
                                CHECK (queue_state IN ('PENDING', 'APPROVED', 'REJECTED')),
    resolved_by_type            TEXT CHECK (resolved_by_type IN ('LOCAL_UI', 'DISCORD_BUTTON')),
    resolved_by_discord_id      TEXT,                       -- Set when resolved_by_type = 'DISCORD_BUTTON'
    resolution_note             TEXT,
    created_at                  TEXT NOT NULL,              -- ISO-8601 UTC
    resolved_at                 TEXT                        -- ISO-8601 UTC
);

CREATE INDEX IF NOT EXISTS idx_approval_pending
    ON approval_queue (queue_state, created_at ASC);

CREATE INDEX IF NOT EXISTS idx_approval_prompt_msg
    ON approval_queue (discord_prompt_message_id)
    WHERE discord_prompt_message_id IS NOT NULL;
```

---

### 2.6 Supporting Cache Tables (`playlist_cache` & `playlist_items_cache`)
These caches allow fast dropdown loading and let dedup catch tracks that were added directly inside the Spotify client (outside Discord).

```sql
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
```

---

## 3. State Transitions

### 3.1 Submission & Approval Lifecycle

```mermaid
stateDiagram-v2
    [*] --> Parsed: LIVE or CATCHUP message contains track link
    Parsed --> IgnoredNoRoute: No matching rule or fallback
    Parsed --> DedupCheck: Matched target playlist(s)

    DedupCheck --> ADDED: Clean track (no match)
    DedupCheck --> PENDING_APPROVAL: Duplicate detected (Tier 1/2/3)

    PENDING_APPROVAL --> ADDED: Approved (Local UI or Discord Button)
    PENDING_APPROVAL --> REJECTED: Rejected (Local UI or Discord Button)

    state ADDED {
        [*] --> QUEUED
        QUEUED --> SYNCED: POST /items returns 2xx
        QUEUED --> FAILED: Retries exhausted
        FAILED --> QUEUED: Manual Retry in UI
    }

    REJECTED --> [*]
    IgnoredNoRoute --> [*]
```

### 3.2 Atomic Resolution Guard (Preventing Double-Adds)
Because an approver can click **Approve** in the Windows app at the exact same moment a moderator clicks the Discord button, resolution uses a single conditional SQL transaction:

```sql
UPDATE approval_queue
SET queue_state            = ?1, -- 'APPROVED' or 'REJECTED'
    resolved_by_type       = ?2, -- 'LOCAL_UI' or 'DISCORD_BUTTON'
    resolved_by_discord_id = ?3,
    resolution_note        = ?4,
    resolved_at            = ?5
WHERE id = ?6
  AND queue_state = 'PENDING';
```

- Check `rows_affected == 1`.
- **If `0`:** Another actor already resolved this item—return `AlreadyResolved` cleanly and do **not** call Spotify again.
- **If `1`:** In the same transaction, update `track_history.status` (`'ADDED'` or `'REJECTED'`) and `track_history.resolved_at` (plus `spotify_add_state = 'QUEUED'` if approved). Only then execute the Spotify `POST /v1/playlists/{id}/items` call, update `spotify_add_state` to `'SYNCED'` (or `'FAILED'`), edit/disable the Discord prompt buttons, and emit `WorkerEvent::ApprovalResolved` to the UI.

---

## 4. Config Backup Export / Import Schema

Exported from **Settings → Backup & Maintenance** as a versioned JSON file:

```json
{
  "format": "community-playlist-manager-backup",
  "schema_version": 1,
  "exported_at": "2026-12-19T00:00:00Z",
  "includes_secrets": false,
  "settings": {
    "dedup.sensitivity": "BALANCED",
    "discord.auto_delete_message": "false"
  },
  "routing_rules": [
    {
      "discord_guild_id": "123456789012345678",
      "discord_channel_id": "234567890123456789",
      "discord_channel_name": "music-drops",
      "rule_mode": "PREFIX",
      "prefix": "!rock",
      "is_fallback": false,
      "target_playlist_id": "37i9dQZF1DXcBWIGoYBM5M",
      "target_playlist_name": "Community Rock",
      "priority": 10,
      "enabled": true
    }
  ]
}
```

- On import, validate `format` and `schema_version`, show a confirmation summary in the UI (number of settings and routing rules to merge/replace), and apply inside a single SQLite transaction.
- Secrets are excluded by default (`includes_secrets: false`) so backups can be shared safely without leaking tokens.
