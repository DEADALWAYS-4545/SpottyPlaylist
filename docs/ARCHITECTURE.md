# Architecture — SpottyPlaylist

This document describes the system architecture, thread/task execution model, cross-thread communication protocol, data storage locations, and repository layout.

---

## 1. High-Level System Diagram

```mermaid
flowchart LR
    subgraph Discord["Discord Platform"]
        DGW["Discord Gateway (WebSocket)"]
        DREST["Discord REST API"]
    end

    subgraph App["SpottyPlaylist (Single Native Windows .exe)"]
        subgraph UIThread["Main OS Thread (GUI & Tray)"]
            EGUI["eframe / egui Renderer\n(GPU, zero HTML, AccessKit)"]
            TRAY["Windows System Tray\n(Show / Pause / Catch-Up / Quit)"]
        end

        subgraph IPC["Bounded Async Channels"]
            CMD["UiCommand (mpsc)"]
            EVT["WorkerEvent (mpsc + request_repaint)"]
            SNAP["StatusSnapshot (watch)"]
        end

        subgraph Worker["Dedicated Tokio Runtime Thread"]
            DC["Discord Client\n(serenity 0.12, rustls)"]
            CU["Downtime Catch-Up\nCoordinator"]
            PIPE["Unified Pipeline\n(Parse -> Route -> Dedup -> Act)"]
            SP["Spotify Client & Token Mgr\n(reqwest, rustls-tls)"]
            TMPL["Reply Template\nRenderer"]
            DB["SQLite Repository\n(sqlx, WAL mode)"]
        end
    end

    subgraph Storage["Local Storage (%LOCALAPPDATA%)"]
        SQLITE[("playlist_history.db")]
        LOGS["Rolling Log Files\n(secrets redacted)"]
    end

    subgraph Spotify["Spotify Web API"]
        AUTH["POST accounts.spotify.com/api/token"]
        SAPI["GET/POST /v1/me/playlists\nGET/POST /v1/playlists/{id}/items\nGET /v1/tracks/{id}"]
    end

    EGUI <--> CMD
    TRAY --> CMD
    EVT --> EGUI
    SNAP --> EGUI
    CMD --> Worker
    Worker --> EVT
    Worker --> SNAP

    DGW <--> DC
    DC <--> DREST
    DC --> PIPE
    CU <--> DREST
    CU --> PIPE
    PIPE <--> DB
    PIPE <--> SP
    PIPE --> TMPL
    TMPL --> DREST
    SP <--> AUTH
    SP <--> SAPI
    DB <--> SQLITE
    Worker --> LOGS
```

### Text Overview

```text
[Discord Gateway / REST]
        |
        v
[Tokio Background Worker] <== UiCommand / WorkerEvent / StatusSnapshot ==> [Main Thread: eframe/egui + Tray + AccessKit]
   |-- serenity 0.12 (rustls)
   |-- Downtime Catch-Up (GetMessages::after)
   |-- Unified Pipeline (Parse -> Route -> Dedup -> Decide -> Persist -> Reply)
   |-- Spotify REST Client (reqwest rustls, silent refresh_token, /items API)
   `-- sqlx SQLite (playlist_history.db, WAL mode)
```

---

## 2. Thread & Task Model

The application runs strictly two execution domains so the UI stays 60 FPS even during slow network calls, catch-up bursts, or SQLite writes:

### 2.1 Main OS Thread (UI + System Tray)
- Owns the Win32 window created by `eframe::run_native`.
- Drives the `egui` immediate-mode render loop and `accesskit` accessibility tree.
- Polls Windows system tray events (`tray-icon`) non-blockingly each frame (or forwards them into `UiCommand`).
- **Hard constraint:** Never executes `block_on`, HTTP calls, Discord calls, or SQLite queries directly. All actions send a `UiCommand` and render cached view-model state updated from `WorkerEvent` / `StatusSnapshot`.

### 2.2 Dedicated Tokio Background Runtime Thread
Spawned during app startup before entering `eframe::run_native`. Runs a multi-threaded Tokio runtime hosting these cooperative tasks:

| Task | Responsibility | Lifecycle |
| --- | --- | --- |
| `supervisor` | Receives `UiCommand`, reloads clients when settings change, broadcasts `StatusSnapshot`, coordinates clean shutdown. | App lifetime |
| `discord_gateway` | Runs Serenity `0.12` shard manager with automatic reconnect; forwards `MessageCreate` and `InteractionCreate` to `pipeline`. | Active while configured & not paused |
| `catchup_runner` | Triggered on startup, gateway `Ready` (reconnect), or manual UI button. Walks configured channels using `GetMessages::after(last_id)`. | On-demand, single-flight per channel |
| `pipeline_worker` | Processes normalized submission jobs (`LIVE` and `CATCHUP`) sequentially per target playlist (or guarded by per-playlist mutex) to prevent intra-burst duplicate races. | App lifetime |
| `token_manager` | Lazily refreshes Spotify access tokens under an `Arc<tokio::sync::Mutex<TokenState>>` so concurrent requests share a single refresh call and preserve rotated `refresh_token` values. | Shared service |
| `playlist_sync_task` | Refreshes `playlist_cache` (`GET /v1/me/playlists`) and target playlist item index (`GET /v1/playlists/{id}/items`) on demand or scheduled interval. | Periodic / on-demand |

### 2.3 Channel Protocol (UI <-> Worker)

| Channel | Type | Direction | Purpose |
| --- | --- | --- | --- |
| `ui_cmd_tx / rx` | `tokio::sync::mpsc::channel(128)` | UI -> Worker | Settings updates, test connections, approve/reject queue items, retry failed adds, CRUD routing rules, fetch/create playlist, trigger catch-up, export CSV/JSON, pause/resume, shutdown. |
| `worker_evt_tx / rx` | `std::sync::mpsc::channel()` or `tokio::sync::mpsc::unbounded_channel()` drained with `try_recv()` | Worker -> UI | New approval item, queue item resolved (e.g., from Discord button), new history row, playlist list loaded, test connection result, toast notification, export completed. Every send invokes `egui_ctx.request_repaint()`. |
| `status_tx / rx` | `tokio::sync::watch::channel<StatusSnapshot>` | Worker -> UI | Low-overhead latest state: Discord connection state, Spotify token health, paused flag, catch-up progress (`channel`, `processed`/`found`), pending approval count, last error summary. |

> **Why `watch` + `mpsc`?** Transient events (toasts, new rows, test results) are never dropped by `mpsc`, while rapidly changing counters/status stay lock-free and never queue backlogs in `watch`.

---

## 3. Sequence Flows

### 3.1 Startup & Reconnect Flow

```mermaid
sequenceDiagram
    participant UI as Main Thread (eframe)
    participant W as Worker (supervisor)
    participant DB as SQLite (sqlx)
    participant SP as Spotify API
    participant DC as Discord Gateway

    UI->>W: Spawn Tokio thread + send EgCtx handle
    W->>DB: Open playlist_history.db (WAL + run migrations)
    DB-->>W: Settings, routing_rules, sync_state
    W-->>UI: WorkerEvent::BootstrapLoaded (or FirstRunRequired)
    alt Configured & Not Paused
        W->>SP: Silent refresh_token exchange (verify health)
        W->>DC: Start Serenity gateway (rustls)
        DC-->>W: Ready event
        W->>W: Trigger Catch-Up per enabled channel
        W-->>UI: StatusSnapshot (Connected / Catching Up)
    end
```

### 3.2 Live Submission Flow

```mermaid
sequenceDiagram
    participant U as Discord Member
    participant DC as Serenity Handler
    participant P as Unified Pipeline
    participant SP as Spotify API
    participant DB as SQLite

    U->>DC: Message with Spotify track URL
    DC->>P: SubmissionJob { source: LIVE }
    P->>P: Parse track IDs & match routing_rules
    P->>SP: GET /v1/tracks/{id} (metadata + optional ISRC)
    P->>DB: 3-tier dedup check per target playlist
    alt Clean Track
        P->>SP: POST /v1/playlists/{id}/items
        P->>DB: Insert track_history (ADDED) & advance last_processed_message_id
        P->>DC: Reply with rendered track_added template
    else Suspected Duplicate
        P->>DB: Insert track_history (PENDING_APPROVAL) + approval_queue (PENDING)
        P->>DC: Reply with duplicate_flagged embed + Approve/Reject buttons
        P->>DB: Update approval_queue.discord_prompt_message_id
    end
    opt auto_delete_submission_message == true
        P->>DC: Delete member message (best-effort)
    end
```

### 3.3 Graceful Shutdown
1. User clicks **Quit** in tray menu (or closes window when close-to-tray is disabled).
2. UI sends `UiCommand::Shutdown`.
3. `supervisor` cancels the root `CancellationToken`.
4. `discord_gateway` disconnects shards cleanly; `catchup_runner` stops at the next message checkpoint (cursor is already persisted per processed message).
5. `pipeline_worker` finishes any in-flight SQLite transaction / Spotify write (bounded timeout, e.g., 5 s).
6. SQLite pool closes cleanly, flushing WAL checkpoint (`PRAGMA wal_checkpoint(PASSIVE)`).
7. Main thread exits `eframe::run_native`.

---

## 4. Exact Project Folder Structure

Planned layout once Phase 1 implementation is approved:

```text
Spottyplaylist/
├── AGENT.md
├── Cargo.toml
├── Cargo.lock
├── build.rs                      # Windows app icon / version resource embedding
├── docs/
│   ├── ARCHITECTURE.md
│   ├── DATA_MODEL.md
│   ├── SPOTIFY_AND_DISCORD.md
│   ├── UI_AND_ACCESSIBILITY.md
│   └── ROADMAP.md
├── assets/
│   ├── app.ico                   # Windows executable & tray icon
│   ├── tray_active.png
│   └── tray_paused.png
├── migrations/
│   └── 0001_initial_schema.sql   # Embedded via sqlx::migrate!
├── src/
│   ├── lib.rs                    # Library crate root for shared modules & integration tests
│   ├── main.rs                   # Entry point, tracing init, spawn worker, run eframe
│   ├── error.rs                  # Typed domain error enums (thiserror)
│   ├── types/
│   │   ├── mod.rs
│   │   ├── domain.rs             # TrackMetadata, SubmissionStatus, DuplicateMatch, RoutingRule
│   │   ├── ipc.rs                # UiCommand, WorkerEvent, StatusSnapshot
│   │   └── settings.rs           # AppSettings, Secret structs (redacted Debug), SensitivityPreset
│   ├── db/
│   │   ├── mod.rs                # Pool initialization, WAL pragmas, migrations
│   │   ├── settings_repo.rs      # settings CRUD + backup export/import
│   │   ├── routing_repo.rs       # routing_rules CRUD
│   │   ├── sync_repo.rs          # channel_sync_state cursor updates
│   │   ├── history_repo.rs       # track_history insert, search/filter queries, retry state
│   │   ├── approval_repo.rs      # approval_queue CRUD + atomic resolve transition
│   │   └── cache_repo.rs         # playlist_cache & playlist_items_cache for dedup
│   ├── config/
│   │   ├── mod.rs
│   │   ├── secrets.rs            # SecretProtector trait + PlaintextProtector (DPAPI slot in Phase 4)
│   │   ├── templates.rs          # Default reply templates & safe placeholder renderer
│   │   └── validation.rs         # Credential / ID / prefix / URL validation helpers
│   ├── spotify/
│   │   ├── mod.rs
│   │   ├── auth.rs               # Silent refresh_token exchange, Mutex, rotation handling
│   │   ├── client.rs             # Direct reqwest REST client (/me/playlists, /items, /tracks)
│   │   └── models.rs             # Serde structs (resilient item/track & optional ISRC)
│   ├── discord/
│   │   ├── mod.rs
│   │   ├── bot.rs                # Serenity 0.12 client builder (rustls_backend) & lifecycle
│   │   ├── handler.rs            # MessageCreate & InteractionCreate event forwarding
│   │   ├── catchup.rs            # GetMessages::after pagination loop
│   │   ├── actions.rs            # Send/edit replies, build approval buttons, optional delete
│   │   └── commands.rs           # Optional lightweight helper (no slash-command bloat)
│   ├── pipeline/
│   │   ├── mod.rs
│   │   ├── parser.rs             # Regex extraction of Spotify track URLs/URIs + prefixes
│   │   ├── router.rs             # 1-to-1, Broadcast, Tag/Prefix + fallback evaluation
│   │   ├── dedup.rs              # 3-tier dedup engine + title/artist normalization
│   │   └── processor.rs          # Shared LIVE/CATCHUP & approval resolution orchestrator
│   ├── worker/
│   │   ├── mod.rs
│   │   ├── runtime.rs            # Tokio thread bootstrap, supervisor loop, shutdown
│   │   └── handlers.rs           # UiCommand dispatch handlers
│   ├── export/
│   │   ├── mod.rs
│   │   ├── csv_export.rs
│   │   └── json_export.rs
│   ├── tray/
│   │   └── mod.rs                # Windows system tray icon & context menu
│   └── ui/
│       ├── mod.rs
│       ├── app.rs                # eframe::App implementation, nav shell, event polling
│       ├── state.rs              # UI-side view-model cache & form drafts
│       ├── theme.rs              # Dark, Light, High-Contrast palettes & 100%-175% zoom
│       ├── a11y.rs               # AccessKit helper widgets & focus management
│       ├── widgets/
│       │   ├── mod.rs
│       │   ├── status_bar.rs
│       │   ├── secret_input.rs   # Masked text field with reveal toggle & copy guard
│       │   └── confirm_dialog.rs
│       └── views/
│           ├── mod.rs
│           ├── setup_wizard.rs   # First-Run Setup flow
│           ├── approval_queue.rs # Duplicate review queue
│           ├── history_log.rs    # Searchable history + CSV/JSON export
│           ├── routing_rules.rs  # 1-to-1, Broadcast, Prefix builder + playlist creator
│           └── settings.rs       # Tabbed in-app configuration & backups
└── tests/
    ├── parser_and_router_tests.rs
    ├── dedup_tests.rs
    ├── db_transitions_tests.rs
    └── spotify_client_mock_tests.rs
```

---

## 5. Local Data Directory Layout (Windows)

All persistent runtime files live inside the current user's Local AppData directory (no manual config files in the `.exe` folder):

```text
%LOCALAPPDATA%\CommunityPlaylistManager\
├── playlist_history.db           # Primary open SQLite database (history, queue, settings, rules)
├── playlist_history.db-wal       # SQLite WAL file (managed automatically)
├── playlist_history.db-shm       # SQLite shared memory index
├── logs\
│   └── cpm.YYYY-MM-DD.log        # Structured tracing logs (7-day rolling retention, secrets redacted)
└── backups\                      # Default save directory suggested for manual backup exports
```

> `eframe` UI persistence (`eframe::Storage` for window size/position) also stays in standard app data and stores **no credentials or business data**.
