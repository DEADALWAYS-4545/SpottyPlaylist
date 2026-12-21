# Spotify & Discord Integration Specification

This document specifies exact REST endpoints, scopes, token lifecycle, Discord intents/permissions, URL parsing, routing evaluation, downtime catch-up, and 3-tier duplicate detection.

---

## 1. Spotify Web API Specification

### 1.1 Transport & Client Rules
- Direct HTTPS requests using `reqwest` (`rustls-tls`, `json`) + `serde` + `serde_json`.
- Zero Spotify wrapper crates. Zero OpenSSL.
- Send a clear `User-Agent` header (e.g., `CommunityPlaylistManager/<version>`).
- Never include any Discord user ID, username, display name, or message text in any Spotify request.

### 1.2 Required OAuth Scopes
The host's pre-generated `refresh_token` must grant these scopes:

| Scope | Why Needed |
| --- | --- |
| `playlist-read-private` | List private playlists via `GET /v1/me/playlists` and read items for dedup |
| `playlist-read-collaborative` | Include collaborative playlists in picker and dedup sync |
| `playlist-modify-public` | Add tracks to public playlists (`POST /v1/playlists/{id}/items`) and create public playlists |
| `playlist-modify-private` | Add tracks to private playlists and create private playlists |

### 1.3 Exact Endpoints Used

| Operation | Method & URL | Notes / 2026 Constraints |
| --- | --- | --- |
| Refresh access token | `POST https://accounts.spotify.com/api/token` | `application/x-www-form-urlencoded`; `grant_type=refresh_token&refresh_token=...`; HTTP Basic Auth (`base64(client_id:client_secret)`) |
| List host playlists | `GET https://api.spotify.com/v1/me/playlists?limit=50&offset={n}` | Paginate until `next` is `null`. Powers Settings/Routing dropdowns |
| Create playlist | `POST https://api.spotify.com/v1/me/playlists` | JSON body: `{ name, description, public, collaborative: false }`. Does **not** accept `uris` |
| Read playlist items | `GET https://api.spotify.com/v1/playlists/{playlist_id}/items?limit=100&offset={n}` | Optional `market`. Use `serde(alias = "track")` on the `item` field to tolerate both payload shapes cleanly |
| Add items to playlist | `POST https://api.spotify.com/v1/playlists/{playlist_id}/items` | JSON body: `{ "uris": ["spotify:track:..."] }`. Batch up to **100 URIs** per request. Omit `position` to append |
| Fetch track metadata | `GET https://api.spotify.com/v1/tracks/{track_id}` | Optional `market`. Returns `name`, `artists`, `album`, `duration_ms`, and `external_ids.isrc` (when present) |

> **2026 Spotify Web API Notes:**
> - **Updated `/items` endpoints:** Always use `/v1/playlists/{playlist_id}/items` and `/v1/me/playlists`; do not use deprecated `/tracks` or `/users/{user_id}/playlists` write paths.
> - **Developer App Requirement:** Spotify requires an active Premium subscription on the developer account registering an app (as of Feb 2026).
> - **ISRC Resilience:** In February 2026 Spotify temporarily removed `external_ids` (containing `isrc`) before restoring it in March 2026. Our `TrackMetadata.isrc` is strictly `Option<String>`, so duplicate detection gracefully falls back to Tier 3 (`normalized title + primary artist`) if Spotify omits `external_ids`.
> - **Single-track metadata:** Prefer single-track `GET /v1/tracks/{id}` (with short-lived in-memory LRU cache) instead of bulk `GET /v1/tracks` which may be restricted on Development Mode apps.
> - **Podcast episodes:** This app targets music tracks (`spotify:track:*`). Episode/album/playlist URLs are safely ignored (or noted cleanly in logs) without failing the message.

### 1.4 Silent Background Token Refresh & Rotation

There is **no** interactive Spotify login window or localhost callback server inside the app.

State held in `Arc<tokio::sync::Mutex<TokenState>>`:
- `access_token: Option<String>`
- `expires_at: Option<tokio::time::Instant>`
- `refresh_token: String` (custom `Debug` prints `"[REDACTED]"`)

Algorithm:
1. Before each API call, acquire the mutex:
   - If `access_token` is present and `now + 60s < expires_at`, reuse it immediately.
   - Otherwise, send `POST https://accounts.spotify.com/api/token`.
2. On `200 OK`:
   - Store the new `access_token` and set `expires_at = now + Duration::from_secs(expires_in)`.
   - **Rotation handling:** If the JSON response includes a non-empty `refresh_token` that differs from the stored one, persist the new `refresh_token` into SQLite (`settings` key `spotify.refresh_token`) immediately before releasing the lock. If omitted, retain the existing `refresh_token`.
3. On HTTP `401 Unauthorized` from a Spotify Web API endpoint:
   - Force one refresh (checking whether another concurrent task already refreshed past our failed token), then retry the original request **once**.
4. On `invalid_grant` from `/api/token`:
   - Mark Spotify status as `AuthExpired` in `StatusSnapshot`, emit a high-priority UI notification prompting the host to paste a fresh `refresh_token` in Settings, and pause automated adds without losing queued submissions.

### 1.5 Rate Limiting & Retry Policy
- **HTTP `429 Too Many Requests`:** Parse `Retry-After` header (seconds), sleep for `retry_after + jitter(0..250ms)` (capped at e.g. 60 s per attempt, max 3 retries).
- **HTTP `5xx` / transient network timeout:** Exponential backoff (`500ms`, `1.5s`, `4.5s`, plus jitter), max 3 retries.
- **Exhausted retries:** Persist `spotify_add_state = 'FAILED'` + sanitized `last_error` in `track_history`, update `StatusSnapshot`, and allow one-click manual retry from History Log.
- **Batching:** When bulk-approving or retrying multiple tracks for the same playlist, chunk into slices of at most **100 URIs** per `POST /v1/playlists/{id}/items` call.

---

## 2. Discord Bot Specification (`serenity` 0.12)

### 2.1 Gateway Intents
Enable only the minimal intents needed:

| Intent | Privileged? | Purpose |
| --- | --- | --- |
| `GatewayIntents::GUILDS` | No | Guild/channel metadata cache for UI channel pickers |
| `GatewayIntents::GUILD_MESSAGES` | No | Receive `MessageCreate` events in server channels |
| `GatewayIntents::MESSAGE_CONTENT` | **Yes** | Read message text to detect Spotify URLs and `!prefix` tags (must be enabled in Discord Developer Portal) |

### 2.2 Required Bot Permissions (per routed channel)

| Permission | Required? | Purpose |
| --- | --- | --- |
| `View Channel` | **Yes** | Access routed channels |
| `Read Message History` | **Yes** | Downtime catch-up via `GetMessages::after` |
| `Send Messages` | **Yes** | Send confirmation/duplicate replies |
| `Embed Links` | **Yes** | Rich duplicate approval embeds & metadata cards |
| `Manage Messages` | Optional | Required **only** if `discord.auto_delete_message` is enabled |
| `Send Messages in Threads` | Optional | Required only if monitoring thread channels |

> The Settings UI and First-Run Wizard should display a copyable checklist of these exact intents and permissions (and optionally a generated invite URL containing the right permission bitfield for the user's own `client_id`—displayed as plain text to copy, never opened via an embedded browser).

### 2.3 Interactive Approval Buttons
When a submission is flagged as `PENDING_APPROVAL`, the bot posts a reply message with two `ActionRow` buttons:

| Button | Style | `custom_id` Format | Label |
| --- | --- | --- | --- |
| Approve | `Success` (green) | `cpm:approve:<approval_queue_id>` | `Approve` |
| Reject | `Danger` (red) | `cpm:reject:<approval_queue_id>` | `Reject` |

Authorization & Resolution flow on `InteractionCreate::Component`:
1. Parse `custom_id`; ignore if prefix is not `cpm:`.
2. Check whether `interaction.user.id.to_string()` is contained in `discord.approver_user_ids`.
   - **If not authorized:** Respond with an **ephemeral** message using `templates.unauthorized_button` and stop.
3. Call `db::resolve_approval_atomic(id, action, DISCORD_BUTTON, user_id)`.
   - **If already resolved** (e.g., approved in Windows UI first): Edit the interaction message to disable buttons and reply ephemerally `"Already resolved."`.
   - **If transitioned to `APPROVED`:** Call Spotify `POST /v1/playlists/{id}/items`, update `spotify_add_state`, edit the prompt message to show the resolved outcome (`templates.duplicate_approved` or `templates.spotify_error` if Spotify failed) with **disabled** buttons, and emit `WorkerEvent::ApprovalResolved`.
   - **If transitioned to `REJECTED`:** Edit the prompt message to show `templates.duplicate_rejected` with **disabled** buttons and emit `WorkerEvent::ApprovalResolved`.

---

## 3. URL Parsing & Prefix Extraction

Compiled once via `std::sync::OnceLock<Regex>`:

- **HTTPS track URLs (including localized `/intl-xx/`):**
  `https?://open\.spotify\.com/(?:intl-[a-zA-Z]{2,5}/)?track/([A-Za-z0-9]{22})(?:[/?#][^\s>]*)?`
- **Spotify URIs:**
  `spotify:track:([A-Za-z0-9]{22})`

Rules:
- Strip query strings (`?si=...`, `?utm_source=...`) and trailing punctuation (`>`, `)`, `,`, `.`).
- Canonicalize every matched ID to `spotify:track:<22-char-id>` and `https://open.spotify.com/track/<id>`.
- Deduplicate identical `track_id` values appearing twice in the same Discord message.
- Respect `discord.allow_multiple_links_per_message` (if `false`, process only the first link; if `true`, cap at 10 links per message to prevent spam bursts).
- Extract optional leading prefix token (first whitespace-separated token starting with `!`, `#`, or configured prefix string, matched case-insensitively against `PREFIX` rules for that channel).
- **Short links (`spotify.link/...`):** Documented as out-of-scope for initial MVP to avoid blindly following arbitrary HTTP redirects; can be added optionally behind a strict host-allowlist HEAD check in Phase 4.

---

## 4. Routing Engine Evaluation Order

Given `(discord_channel_id, extracted_prefix)`:

1. Load all enabled `routing_rules` for `discord_channel_id`, ordered by `priority ASC, id ASC`.
2. Evaluate by mode:
   - **If any `PREFIX` rules exist for the channel:**
     - If `extracted_prefix` matches a non-fallback `PREFIX` rule (case-insensitive), target all matching `PREFIX` rules (allows even prefix-to-multi-playlist mirroring!).
     - Else if one or more fallback rows (`is_fallback = 1`) exist, target the fallback playlist(s).
     - Else: emit no target (optionally reply with `templates.no_route_fallback` if `extracted_prefix` was present).
   - **If `BROADCAST` rules exist:** Target **all** enabled `BROADCAST` playlists for the channel.
   - **If `ONE_TO_ONE` rules exist:** Target the highest-priority enabled `ONE_TO_ONE` playlist for the channel.
3. Deduplicate target `playlist_id` values within the same evaluation so a misconfigured duplicate rule never double-adds to the same playlist.

---

## 5. Downtime Catch-Up Algorithm

Triggered automatically when:
- The app starts (if `catchup.enabled_on_startup == true` and not paused).
- Serenity receives a `Ready` event after a disconnect/reconnect.
- The user clicks **Run Catch-Up Now** in the UI or system tray.

Single-flight per channel (protected by a per-channel `Mutex` / `HashSet` in `catchup_runner`).

```text
for each enabled distinct discord_channel_id in routing_rules:
    cursor = db.get_last_processed_message_id(channel_id)

    if cursor is None:
        if bootstrap_policy == START_FROM_NOW:
            latest = discord.get_messages(channel_id, limit=1)
            db.set_last_processed_message_id(channel_id, latest.id or None)
            continue   // Do NOT spam-ingest years of old history on first setup
        else:          // BACKFILL_LAST_N
            msgs = discord.get_messages(channel_id, limit=bootstrap_backfill_limit)
            sort msgs ascending by snowflake (u64)
            process_batch(msgs, source=CATCHUP)
            continue

    // Normal catch-up after known watermark
    loop:
        batch = discord.get_messages(channel_id, after=cursor, limit=100)
        if batch is empty:
            break
        sort batch ascending by snowflake (u64)   // Oldest missed message first

        for msg in batch:
            check cancellation_token
            if msg.author.bot and ignore_bot_messages:
                advance_cursor(channel_id, msg.id)
                continue
            pipeline.process_message(msg, source=CATCHUP)
            advance_cursor(channel_id, msg.id)    // Checkpointed per message!
            throttle slightly if batch had Spotify calls

        if batch.len() < 100:
            break
        cursor = max snowflake in batch

    db.update_last_catchup_at(channel_id, now_utc)
```

### Key Edge Cases
- **Snowflake comparison:** Always parse Discord IDs as `u64` when comparing/sorting.
- **Overlapping live + catch-up events:** Protected by `UNIQUE(discord_message_id, track_id, target_playlist_id)` in `track_history` and by advancing `last_processed_message_id` monotonically (`new_id_u64 > current_id_u64`).
- **Deleted/inaccessible channels:** Catch `403`/`404` per channel, record in `channel_sync_state.last_error`, emit warning event to UI, and continue catching up remaining channels.
- **Rate limits during big backlog:** Add a small inter-message pacing delay when sending replies and rely on Serenity's built-in Discord REST rate limiter.

---

## 6. Duplicate Detection Rules (Per Target Playlist)

Every check is strictly scoped to a **single `target_playlist_id`**. The same song is allowed in two *different* playlists (e.g., `!rock` and `!workout`) without flagging.

Checks run against **both**:
1. Local `track_history` rows for `target_playlist_id` where `status IN ('ADDED', 'PENDING_APPROVAL')` (catches both already-added and currently pending duplicates).
2. `playlist_items_cache` for `target_playlist_id` (when `dedup.check_live_playlist_cache == true` — catches songs added directly in the Spotify app).

### 3-Tier Evaluation Order

| Tier | Reason Enum | Rule | Similarity |
| --- | --- | --- | --- |
| **1** | `EXACT_TRACK_ID` | `candidate.track_id == existing.track_id` | `1.0` |
| **2** | `ISRC_MATCH` | Both `isrc` values are non-empty and equal (case-insensitive, trimmed). Catches identical recordings across singles, compilations, and deluxe editions. | `1.0` |
| **3** | `TITLE_ARTIST_MATCH` | Normalized `title + primary_artist` match (exact normalized match in `BALANCED`/`LENIENT`, or Jaro-Winkler / normalized Levenshtein >= threshold in `LENIENT`). | `1.0` (exact norm) or score |

### Normalization Rules (for `normalized_title_artist`)
1. Lowercase Unicode text.
2. Strip bracketed/parenthetical edition noise in `BALANCED` and `LENIENT` modes:
   - e.g., `(Remastered 2011)`, `- 2015 Remaster`, `[Deluxe Edition]`, `(Explicit)`, `(Single Version)`, `(Radio Edit)`, `(feat. X)` / `(ft. X)`.
   - Keep **meaningful** variants distinct unless configured otherwise (e.g., `(Live)`, `(Acoustic)`, `(Remix)` are retained in `BALANCED`, optionally loosened in `LENIENT`).
3. Strip punctuation and replace `&` / `and` consistently where appropriate.
4. Collapse consecutive whitespace to a single space and trim.
5. Concatenate as `"{norm_title}::{norm_primary_artist}"`.

### Sensitivity Presets

| Preset | Tier 1 (`track_id`) | Tier 2 (`ISRC`) | Tier 3 (`title + artist`) |
| --- | --- | --- | --- |
| `STRICT` | Enabled | Enabled | Disabled (exact recording IDs only) |
| `BALANCED` *(default)* | Enabled | Enabled | Enabled (exact normalized match; keeps Live/Remix/Acoustic distinct) |
| `LENIENT` | Enabled | Enabled | Enabled (exact norm + fuzzy similarity >= `dedup.title_artist_fuzzy_threshold`, default `0.92`) |

> When `isrc` is `None` (e.g., missing metadata from Spotify), Tier 2 is skipped silently and Tier 3 remains active in `BALANCED` / `LENIENT` modes.
