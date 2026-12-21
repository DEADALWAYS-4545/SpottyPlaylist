# AGENT.md — SpottyPlaylist

> **Project Status:** Documentation-first design phase. **Do NOT create `Cargo.toml`, `src/`, or write any Rust code until the user explicitly approves the architecture docs.**

This file defines mandatory rules, invariants, module boundaries, and engineering conventions for all coding sessions on **SpottyPlaylist**.

---

## 1. Non-Negotiable Rules

### 1.1 Pure Rust Native Windows App (Zero HTML / Zero WebView)
- UI **must** be built exclusively with `eframe` + `egui` + `egui_extras` (GPU-rendered native desktop UI).
- **Zero HTML, CSS, JavaScript, WebView2, Tauri, Electron, or embedded browser UI** anywhere in the application.
- Must compile to a single standalone Windows executable (`.exe`). Release builds should set `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` so no stray console window appears.

### 1.2 `rustls`-Only TLS (Zero OpenSSL)
- Every TLS-capable dependency **must** use `rustls` and never OpenSSL or `native-tls`:
  - `serenity = { version = "0.12", default-features = false, features = ["client", "gateway", "model", "cache", "rustls_backend"] }`
  - `reqwest = { version = "0.12", default-features = false, features = ["json", "rustls-tls"] }`
- Verify with `cargo tree` during Phase 1 and Phase 4 that neither `openssl-sys` nor `native-tls` is pulled into the dependency graph.

### 1.3 2026 Spotify Web API `/items` Requirement (No Bloat Wrappers)
- Call the Spotify Web API directly using `reqwest` + `serde` + `serde_json`. Do **not** add third-party Spotify wrapper crates (e.g., `rspotify`).
- Use the **updated 2026 playlist endpoints**:
  - `POST https://api.spotify.com/v1/playlists/{playlist_id}/items` (batching up to 100 URIs per request)
  - `GET https://api.spotify.com/v1/playlists/{playlist_id}/items` (resilient deserialization supporting both `item` and `track` keys)
  - `GET https://api.spotify.com/v1/me/playlists`
  - `POST https://api.spotify.com/v1/me/playlists`
  - `GET https://api.spotify.com/v1/tracks/{id}` (prefer single-track lookup over restricted batch endpoints)
- Do **not** use deprecated `/v1/playlists/{playlist_id}/tracks` or `/v1/users/{user_id}/playlists` endpoints.
- **No interactive Spotify OAuth login screen or local callback server inside the app.** Authentication uses a silent background `refresh_token` exchange via `POST https://accounts.spotify.com/api/token`. Handle `refresh_token` rotation atomically when Spotify returns a new one.

### 1.4 Zero Manual Config Files
- Users must **never** be asked to create or edit `config.toml`, `.env`, YAML, or JSON config files by hand.
- All configuration—tokens, client IDs/secrets, approver Discord user IDs, routing rules, duplicate sensitivity, privacy toggles, reply templates, theme/zoom—is configured inside the app UI and persisted in SQLite (`playlist_history.db`).
- Optional config export/import backup is initiated solely from inside the Settings UI.

### 1.5 Privacy & Anonymity Invariants
- Only the host/community Spotify account ever authenticates with or writes to Spotify.
- Community members' Discord user IDs, usernames, display names, or message contents must **never** be transmitted to Spotify in any request field, playlist description, or header.
- Discord user/message/channel IDs are stored strictly locally in SQLite for auditing, idempotency, catch-up, and moderation.
- When `auto_delete_submission_message` is enabled, delete the member's Discord message only after it has been parsed and persisted (and only if the bot holds `Manage Messages`; fail gracefully without losing the track).

### 1.6 Flexible Identity
- Never hardcode guild IDs, channel IDs, playlist IDs, approver user IDs, bot tokens, or Spotify app credentials.
- Everything is runtime-configurable so the app can run under any server owner, moderator, or shared community account.

---

## 2. Approved Tech Stack

| Concern | Crate / Technology | Notes |
| --- | --- | --- |
| GUI | `eframe`, `egui`, `egui_extras` | Enable `accesskit` and `persistence` features |
| Async Runtime | `tokio` | Runs on a dedicated background worker thread |
| Discord | `serenity` `0.12` | `rustls_backend`, no `native_tls_backend` |
| HTTP / Spotify | `reqwest`, `serde`, `serde_json` | `rustls-tls`, direct REST calls |
| Database | `sqlx` (`sqlite`, `runtime-tokio`, `migrate`) | Embedded SQLite (`playlist_history.db`), WAL mode |
| Parsing & IDs | `regex`, `url` (optional), `chrono` / `time` | Compiled once via `std::sync::OnceLock` |
| Logging | `tracing`, `tracing-subscriber` | Structured logs with secret redaction |
| Errors | `thiserror` (+ `anyhow` only at top-level startup) | Typed domain errors inside modules |
| System Tray | `tray-icon` (pure Rust Win32 tray) | Check compatibility with `eframe` event loop |
| Export | `csv`, `serde_json` | One-click history CSV/JSON export |

> Note: Pin exact compatible versions when initializing `Cargo.toml` in Phase 1. Keep `Cargo.lock` committed.

---

## 3. Module Boundaries

Strict one-way dependency rules prevent UI freezing and spaghetti coupling:

- `src/types/` — Shared domain types, enums (`SubmissionStatus`, `SubmissionSource`, `DuplicateReason`, `RoutingMode`, `QueueState`), `UiCommand`, `WorkerEvent`, `AppSnapshot`. Zero I/O, zero `egui`, zero `sqlx`.
- `src/error.rs` — Typed error enums (`SpotifyError`, `DiscordError`, `DbError`, `RoutingError`, `ConfigError`, `AppError`).
- `src/db/` — All `sqlx` queries, migrations, transactions, backup export/import. No `egui`, no HTTP, no Serenity.
- `src/config/` — Typed settings loader/validator backed by `db`, plus reply template rendering and secret redaction helpers.
- `src/spotify/` — Direct `reqwest` Spotify Web API client, silent token refresh + rotation mutex, retry/rate-limit handling (`429 Retry-After`, `401` single refresh retry, `5xx` backoff). No `db` writes directly except via injected callback or returned new `refresh_token`.
- `src/discord/` — Serenity `0.12` event handler, gateway lifecycle, `GetMessages::after` catch-up fetcher, interactive approval button handler, message sender/deleter. No direct Spotify HTTP calls.
- `src/pipeline/` — Pure & orchestrated business logic:
  - `parser.rs` — Spotify track URL/URI extraction & validation.
  - `router.rs` — 1-to-1, Broadcast/Mirror, and Tag/Prefix + fallback matching.
  - `dedup.rs` — 3-tier per-playlist duplicate detection + text normalization.
  - `processor.rs` — Unified submission pipeline shared by `LIVE` and `CATCHUP` events and approval resolution.
- `src/worker/` — Owns the Tokio runtime handle, coordinates `discord`, `spotify`, `db`, and `pipeline`, processes `UiCommand`, emits `WorkerEvent`.
- `src/ui/` — Pure `eframe`/`egui` views, theme/zoom styling, `accesskit` annotations, view-model state, keyboard shortcuts. **Never blocks on async I/O or SQLite queries on the UI thread.**
- `src/tray/` — Windows system tray icon, menu actions, show/hide window requests.
- `src/export/` — CSV/JSON song history serialization.

---

## 4. Error Handling & Reliability Conventions

1. **No panics in production paths:** Avoid `.unwrap()` and `.expect()` outside tests and static `OnceLock<Regex>` initialization.
2. **Typed errors:** Return `Result<T, ModuleError>` across module boundaries. Add context without leaking secrets (tokens, client secrets, Authorization headers).
3. **Never silently drop tracks:** If Spotify returns `429` or `5xx`, retry with bounded exponential backoff (respecting `Retry-After`). If retries exhaust, persist the track with `spotify_add_state = 'FAILED'` and `last_error` so the host can retry from the UI.
4. **Atomic approval resolution:** Both UI clicks and Discord button clicks call the same `db::resolve_approval_atomic` transition (`WHERE queue_state = 'PENDING'`). Only the caller that updates 1 row proceeds to call Spotify and edit the Discord prompt.
5. **Cancellation & shutdown:** Use `tokio_util::sync::CancellationToken` (or watch channel) so closing the app flushes pending DB writes and shuts down the Discord gateway cleanly.
6. **Secret redaction:** Implement custom `Debug` on credential structs (`SpotifyCredentials`, `DiscordCredentials`, `AppSecrets`) that prints `"[REDACTED]"`. Never log tokens, secrets, or Authorization headers at any `tracing` level.

---

## 5. Coding & Accessibility Conventions

- **Formatting & lints:** Code must pass `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` (or documented targeted allows).
- **SQL safety:** Use bound parameters (`sqlx::query(...).bind(...)`) for all queries. Never interpolate user text, track titles, or prefixes into SQL strings.
- **UI responsiveness:** Communicate with the worker exclusively via channels. Call `egui_ctx.request_repaint()` whenever the worker pushes a `WorkerEvent`.
- **Accessibility by default:** Every custom control, icon button, and status indicator must have clear text or `accesskit` label, keyboard focusability, and non-color-only state cues (icon + label + color).
- **Small, focused tests:** Unit test `parser`, `router`, `dedup` normalization, template rendering, and state transitions thoroughly. Use mock HTTP responses for Spotify `/items` and token refresh rotation tests.
- **Documentation sync:** When changing schema, API endpoints, template variables, or module layout, update the corresponding file under `docs/` in the same change.
