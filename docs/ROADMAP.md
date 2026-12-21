# Implementation Roadmap — SpottyPlaylist

> **Current Gate:** **Phase 4 complete & verified** — all 4 phases delivered. `cargo check --all-targets`, `cargo clippy --all-targets -- -D warnings`, **20/20 tests across 7 suites**, zero OpenSSL/`native-tls`, and `cargo build --release` (`target\release\SpottyPlaylist.exe`, 24,146,944 bytes / ~23.0 MiB) all passed.

---

## Locked-In Design Decisions

1. **Database path:** `%LOCALAPPDATA%\CommunityPlaylistManager\playlist_history.db` (standard inspectable SQLite, plus **Open Data Folder** button in Phase 3 Settings).
2. **Secrets at rest:** OS-user-scoped `%LOCALAPPDATA%` SQLite via `src/config/secrets.rs` (`SecretProtector` trait + `PlaintextProtector`) in Phase 1; swap in Windows DPAPI in Phase 4.
3. **Catch-up bootstrap default:** `START_FROM_NOW` on first launch; `BACKFILL_LAST_N` selectable in Settings.
4. **Live playlist cache:** Sync existing Spotify playlist items into `playlist_items_cache` so manually added Spotify tracks also trigger dedup.
5. **Short links (`spotify.link/...`):** Deferred to Phase 4; stick to `open.spotify.com/track/...` and `spotify:track:...` for Phases 1–2.
6. **Export/backup file dialogs:** `rfd` (native Win32 Common Item Dialog, zero HTML/WebView).

---

## Phase Overview

```mermaid
flowchart LR
    P0["Phase 0: Docs & Design Review (Current)"] --> P1["Phase 1: Core DB + Spotify/Discord Clients"]
    P1 --> P2["Phase 2: Routing + Dedup + Catch-Up"]
    P2 --> P3["Phase 3: Full eframe UI + Tray + Accessibility"]
    P3 --> P4["Phase 4: Polish + Testing + Release .exe"]
```

---

## Phase 1: Core DB + Spotify & Discord Clients

**Goal:** Establish a clean pure-Rust, `rustls`-only Cargo project with working SQLite persistence, silent Spotify Web API integration (`/items` endpoints), and basic Serenity 0.12 gateway connectivity—verified via unit/mock tests.

### Deliverables
- Initialize `Cargo.toml` with exact approved crates (`eframe`, `egui`, `egui_extras` with `accesskit`/`persistence`, `tokio`, `serenity 0.12` with `rustls_backend`, `reqwest` with `rustls-tls`, `sqlx` SQLite, `serde`/`serde_json`, `regex`, `tracing`, `thiserror`).
- Verify `cargo tree` contains **zero** `openssl-sys`, `native-tls`, or WebView dependencies.
- Implement `src/error.rs`, `src/types/` (including custom redacted `Debug` for secret structs).
- Create `migrations/0001_initial_schema.sql` and `src/db/` repositories (`settings`, `routing_rules`, `channel_sync_state`, `track_history`, `approval_queue`, `playlist_cache`, `playlist_items_cache`) with WAL mode pragmas.
- Implement `src/spotify/auth.rs` (silent `refresh_token` exchange, mutex coalescing, atomic rotation callback) and `src/spotify/client.rs`:
  - `GET /v1/me/playlists` (paginated)
  - `POST /v1/me/playlists`
  - `GET /v1/playlists/{playlist_id}/items` (resilient `item`/`track` deserialization)
  - `POST /v1/playlists/{playlist_id}/items` (batch up to 100 URIs)
  - `GET /v1/tracks/{id}` (optional `external_ids.isrc`)
  - Rate-limit `429 Retry-After`, single `401` retry, bounded `5xx` backoff.
- Implement `src/discord/bot.rs` (Serenity `0.12`, `GUILDS` + `GUILD_MESSAGES` + `MESSAGE_CONTENT` intents, graceful disconnect).

### Definition of Done
- `cargo check`, `cargo fmt --check`, and `cargo clippy --all-targets -- -D warnings` pass cleanly.
- SQLite migration + CRUD + atomic resolution tests pass in-memory / temp DB.
- Mock HTTP tests verify Spotify token refresh, `refresh_token` rotation persistence, `429`/`401` handling, 100-URI chunking, and `/items` parsing both with and without `external_ids.isrc`.
- Zero OpenSSL/native-tls in `cargo tree`.

---

## Phase 2: Routing + Dedup + Catch-Up

**Goal:** Build and verify the entire headless submission pipeline shared identically by live Discord messages and downtime catch-up.

### Deliverables
- `src/pipeline/parser.rs` — Regex extraction for `open.spotify.com/[intl-xx/]track/{id}` and `spotify:track:{id}`, query stripping, multi-link handling, leading prefix extraction.
- `src/pipeline/router.rs` — Evaluation for `ONE_TO_ONE`, `BROADCAST`, and `PREFIX` + fallback rules, deduplicating target playlists per message.
- `src/pipeline/dedup.rs` — 3-tier per-playlist duplicate detector (`EXACT_TRACK_ID`, `ISRC_MATCH`, `TITLE_ARTIST_MATCH`), edition-noise normalization, `STRICT` / `BALANCED` / `LENIENT` presets, checking both `track_history` and `playlist_items_cache`.
- `src/config/templates.rs` — Safe `{placeholder}` renderer and default templates.
- `src/pipeline/processor.rs` — Unified `LIVE`/`CATCHUP` orchestrator, persistence, `spotify_add_state` tracking, optional best-effort Discord message auto-delete.
- `src/discord/actions.rs` & `src/discord/handler.rs` — Interactive `Approve` / `Reject` buttons (`cpm:approve:<id>`, `cpm:reject:<id>`), strict `approver_user_ids` enforcement, ephemeral unauthorized notice, prompt button disabling after resolution.
- `src/discord/catchup.rs` — Single-flight `GetMessages::after(last_id)` pagination loop, numeric `u64` snowflake sorting, `START_FROM_NOW` vs `BACKFILL_LAST_N` bootstrap policy, per-message cursor checkpointing.
- `src/worker/` — Tokio runtime thread, `UiCommand` / `WorkerEvent` / `StatusSnapshot` channel wiring, graceful shutdown.

### Definition of Done
- Unit tests cover URL edge cases, prefix/fallback/broadcast routing, normalization edge cases (Remaster/Deluxe vs Live/Remix/Acoustic), ISRC-present vs ISRC-absent fallback, and template rendering.
- Concurrency test proves simultaneous UI + Discord button approval executes Spotify `POST /items` **exactly once**.
- Simulated catch-up test verifies idempotency when `LIVE` and `CATCHUP` deliver the same message ID.

---

## Phase 3: Full `eframe` UI + Tray + Accessibility

**Goal:** Deliver the complete native Windows GUI with zero manual config files, system tray operation, and full accessibility support.

### Deliverables
- `src/ui/app.rs` & `src/ui/theme.rs` — Collapsible sidebar shell, status bar, toast manager, Dark/Light/High-Contrast themes.
- `src/ui/views/setup_wizard.rs` — 5-step First-Run Setup Wizard (Spotify, Discord Bot, Twitch, First Route, Preferences) with connection tests and permissions checklist.
- `src/ui/views/approval_queue.rs` — Side-by-side duplicate review, match reason badges, multi-select approve/reject, keyboard triage (`J`/`K`/`A`/`R`).
- `src/ui/views/history_log.rs` — Virtualized `egui_extras::TableBuilder`, search/filter bar, local-ID detail drawer, retry failed add button, one-click CSV/JSON export (`src/export/`).
- `src/ui/views/routing_rules.rs` — Rule builder for 1-to-1, Broadcast, and Prefix + fallback; playlist dropdown (`GET /v1/me/playlists`) and Create New Playlist modal (`POST /v1/me/playlists`).
- `src/ui/views/settings.rs` — Tabbed settings (Connections & Secrets with masked inputs, Dedup & Privacy, Reply Templates with live preview, Appearance & Accessibility, Backup & Maintenance JSON export/import).
- `src/tray/mod.rs` — Windows system tray icon (`active`/`paused` states), tooltip count, close-to-tray behavior, menu (`Open`, `Pause/Resume`, `Run Catch-Up Now`, `Pending`, `Quit`).
- `src/ui/a11y.rs` — `accesskit` semantic names on icon-only buttons/badges, logical tab ordering, keyboard shortcuts (`Ctrl+1..4`, `Ctrl+Shift+R`), strong focus rings.

### Definition of Done
- Fresh launch with no pre-existing files opens the First-Run Setup Wizard and completes end-to-end configuration entirely inside the GUI.
- Zero blocking I/O on the UI thread (smooth rendering during catch-up and exports).
- All 6 views (Setup Wizard, Approval Queue, History Log, Discord Mapping, Twitch Mapping, Settings) render cleanly without clipping or overlapping controls.
- Tray close/reopen/pause/quit lifecycle works cleanly on Windows.

---

## Phase 4: Polish + Testing + Release `.exe`

**Goal:** Harden security, accessibility, reliability, and package a clean standalone Windows executable.

### Deliverables
- Optional Windows DPAPI encryption at rest for `is_secret = 1` SQLite values (`CryptProtectData` / `CryptUnprotectData`).
- Optional `spotify.link` short-link resolver (strict host allowlist, opt-in) if requested.
- Screen-reader audit with Windows Narrator and/or NVDA covering all core flows.
- Sleep/wake & network-drop soak test verifying automatic Discord reconnect, catch-up execution, and token refresh recovery.
- Security audit: confirm zero secrets in rolling log files, zero Discord identifiers in outbound Spotify requests, and clean `cargo tree` (`rustls`-only).
- Release build configuration (`build.rs` app icon + version metadata, `#![windows_subsystem = "windows"]`, LTO/strip tuning) producing standalone `SpottyPlaylist.exe` + SHA-256 checksum.

### Definition of Done
- Standalone `.exe` runs cleanly on a clean Windows machine without requiring Rust, OpenSSL, WebView2, or manual config files.
- All automated unit & integration tests pass; manual checklist (setup, live drop, broadcast, prefix, dedup approval via UI & Discord button, downtime catch-up, CSV/JSON export, high-contrast, Narrator, tray) signed off.

---

## Key Risks & Mitigations

| Risk | Mitigation |
| --- | --- |
| Spotify API schema churn (e.g., `item` vs `track`, missing `external_ids.isrc`) | Resilient serde deserialization (`#[serde(alias = "track")]`) and `Option<String>` ISRC with automatic fallback to Tier 3 normalized matching |
| Spotify `refresh_token` expiry or revocation | Dedicated `AuthExpired` status, non-destructive pause (submissions stay queued/recorded), clear in-app prompt to update token |
| Discord `MESSAGE_CONTENT` privileged intent forgotten | Step-by-step setup wizard checklist + diagnostic warning if messages arrive with empty content |
| Simultaneous approval from UI and Discord button | Atomic SQL `UPDATE ... WHERE queue_state = 'PENDING'` returning `rows_affected == 1` |
| `tray-icon` + `eframe` Windows event-loop quirks | Verify early in Phase 3 with a dedicated smoke test (show/hide/focus/quit on Windows 10/11) |
| First-run catch-up spamming old channel history | Default `bootstrap_policy = START_FROM_NOW` (records current latest message ID without ingesting history) |

---

## Pre-Implementation Questions for Review

Before approving Phase 1, please confirm or adjust any of these design defaults:
1. **Default DB location:** `%LOCALAPPDATA%\CommunityPlaylistManager\playlist_history.db` — OK?
2. **Secrets at rest:** Start with OS-user-scoped `%LOCALAPPDATA%` SQLite in Phase 1 and add optional Windows DPAPI encryption in Phase 4 — or require DPAPI from Phase 1?
3. **Catch-up bootstrap default:** `START_FROM_NOW` (safe against ingesting years of old history on first launch), with `BACKFILL_LAST_N` selectable in Settings — OK?
4. **Duplicate handling of `playlist_items_cache`:** Sync existing tracks on Spotify playlists automatically on startup/demand so songs added directly in Spotify also trigger dedup — OK?
5. **Short links (`spotify.link/...`):** Defer to optional Phase 4 enhancement (strict allowlist HEAD resolve) or include in Phase 2?
6. **File dialogs for CSV/JSON export & backup:** Add `rfd` (native Win32 Common Item Dialog, zero HTML/WebView) — OK?
