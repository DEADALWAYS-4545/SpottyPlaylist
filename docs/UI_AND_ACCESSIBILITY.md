# UI & Accessibility Specification

The interface is a pure-Rust GPU-rendered desktop app built with `eframe` + `egui` + `egui_extras` with `accesskit` enabled. Zero HTML, zero WebView2, zero browser chrome.

---

## 1. Global Application Shell & System Tray

```text
+------------------------------------------------------------------------------+
| [=] SpottyPlaylist   [● Discord: OK] [● Spotify: OK] [⏸ Pause]   |
|----------------------------------+-------------------------------------------|
| Navigation Sidebar               |                                           |
|                                  |                                           |
|  > [1] Approval Queue (3)        |         Active View Content Area          |
|    [2] History Log               |      (scrollable, keyboard-navigable,     |
|    [3] Routing Rules             |        scales cleanly 100% - 175%)        |
|    [4] Settings                  |                                           |
|                                  |                                           |
|  ------------------------------  |                                           |
|  [↻ Catch-Up Now]                |                                           |
|  Last sync: 2 min ago            |                                           |
|  Zoom: [100% v]  [◐ Contrast]    |                                           |
+----------------------------------+-------------------------------------------+
| Status bar: Ready | DB: playlist_history.db (WAL) | Toast notification area  |
+------------------------------------------------------------------------------+
```

### Top Status Bar Indicators (Never Color-Only)
- Discord state: icon + label (`● Connected`, `◐ Reconnecting`, `▲ Auth Error`, `○ Paused`).
- Spotify state: icon + label (`● Ready`, `◐ Refreshing`, `▲ Token Expired`, `○ Not Configured`).
- Catch-Up indicator when running: progress text (`Catching up #music-drops: 14 processed`).
- Global **Pause / Resume** button toggling `app.paused`.

### Windows System Tray (`tray-icon`)
- Closing the main window hides it to the system tray when `app.close_to_tray == true` (still processing live submissions and approvals in the background).
- Tray tooltip shows live status & pending approval count (e.g., `SpottyPlaylist — Active (3 pending)`).
- Tray icon swaps visually between active and paused states.
- Tray context menu:
  1. `Open SpottyPlaylist` (restores/focuses window)
  2. `Pause Ingestion` / `Resume Ingestion`
  3. `Run Catch-Up Now`
  4. `Pending Approvals: N` (opens directly to Approval Queue)
  5. Separator
  6. `Quit` (clean shutdown)

---

## 2. Screen-by-Screen Wireframes

### 2.1 First-Run Setup Wizard
Shown automatically when `settings.setup_completed == "false"`. Guides the user through 100% in-app configuration with zero file editing.

```text
+------------------------------------------------------------------+
| Welcome to SpottyPlaylist       Step 1 of 4          |
| [● Credentials] -> [○ Discord Bot] -> [○ Routing] -> [○ Privacy] |
+------------------------------------------------------------------+
| Spotify Account Credentials (Host Only)                          |
| Only this account touches your playlists. Members stay private.  |
|                                                                  |
| Client ID:     [ ____________________________________ ]          |
| Client Secret: [ •••••••••••••••••••••• ] [Show]                 |
| Refresh Token: [ •••••••••••••••••••••• ] [Show]                 |
|                                                                  |
| [Test Spotify Connection]   Status: ● Verified (12 playlists)    |
|                                                                  |
| Note: Uses silent background refresh_token exchange. No browser  |
| login screen runs inside this app.                               |
+------------------------------------------------------------------+
|                                [Back]   [Skip for Now]  [Next >] |
+------------------------------------------------------------------+
```

- **Step 1 — Spotify Credentials:** Client ID, masked Client Secret, masked Refresh Token, optional Market code, `[Test Spotify Connection]` button (fetches playlist count via `GET /v1/me/playlists`).
- **Step 2 — Discord Bot:** Masked Bot Token, Approver Discord User IDs (add/remove chip list with snowflake validation), copyable required-intents/permissions checklist (`MESSAGE_CONTENT`, etc.), `[Test Discord Token]` button.
- **Step 3 — Twitch (Optional):** One-click browser sign-in (OAuth 2.0 PKCE loopback) for the Broadcaster account (Channel Points) and optional separate Bot account (chat commands/replies), or skip if Discord-only.
- **Step 4 — First Routing Rule:** Pick Discord channel ID (manual snowflake entry), pick routing mode (`1-to-1` / `Broadcast` / `Prefix`), and target Spotify playlist ID.
- **Step 5 — Privacy & Preferences:** Duplicate sensitivity (`STRICT` / `BALANCED` / `LENIENT`), auto-delete Discord message toggle, catch-up bootstrap policy (`Start from now` vs `Backfill last N`), DPAPI encryption, minimize-to-tray, `[Finish Setup]` sets `setup_completed = true` and starts the worker.

---

### 2.2 Approval Queue
Dedicated triage screen for suspected duplicates (`queue_state = 'PENDING'`).

```text
+------------------------------------------------------------------------------+
| Approval Queue (3 pending)          [Refresh Cache] [Approve Selected]       |
| Filter: [All Playlists v] [All Reasons v]                                    |
+------------------------------------------------------------------------------+
| [ ] Song A — Artist X            Reason: [ISRC MATCH]                        |
|     Target: Community Rock       Source: LIVE | #music-drops | 12:04         |
|     +----------------------------------------------------------------------+ |
|     | Submitted:  Song A (Deluxe 2024) — Artist X  | ID: 4iV5... | ISRC:.. | |
|     | Existing:   Song A (Single)      — Artist X  | ID: 1301... | ISRC:.. | |
|     +----------------------------------------------------------------------+ |
|     [✓ Approve & Add (A)]   [✕ Reject (R)]   [Note: ______________]          |
+------------------------------------------------------------------------------+
```

- Shows clear **non-color-only match reason badges**:
  - `≡ Exact Track ID`
  - `◎ ISRC Match`
  - `≈ Title + Artist Match (94%)`
- Side-by-side comparison of **Submitted** vs **Existing** track (album edition, duration, track ID, ISRC).
- Displays Discord prompt status (`Buttons active in #music-drops` or `No Discord prompt`).
- If resolved externally via Discord buttons, the row disappears smoothly with a toast (`Approved by approver via Discord`).
- Keyboard shortcuts when focused on queue: `J`/`K` (or Arrow Up/Down) select row, `A` approve, `R` reject, `Space` toggle multi-select checkbox.

---

### 2.3 History Log
Transparent, searchable audit view backed by `track_history`.

```text
+------------------------------------------------------------------------------+
| History Log (1,284 records)              [Export CSV]  [Export JSON]         |
| Search: [______________________]  Status: [All v]  Source: [All v]           |
| Playlist: [All Playlists v]       Channel: [All v]  [Reset Filters]          |
+------------------------------------------------------------------------------+
| Time        | Track             | Artist    | Playlist  | Status     | Src   |
|-------------+-------------------+-----------+-----------+------------+-------|
| 12:04:11    | Song A            | Artist X  | Rock      | [◷ Pending]| LIVE  |
| 12:01:02    | Song B            | Artist Y  | Chill     | [✓ Added]  | LIVE  |
| 11:45:00    | Song C            | Artist Z  | Rock      | [⚠ Failed] | CATCH |
| 11:44:55    | Song D            | Artist W  | Rock      | [✕ Reject] | CATCH |
+------------------------------------------------------------------------------+
| Selected Record Details (Drawer / Side Panel):                               |
|   Spotify URI: spotify:track:...    ISRC: USRC17607839                       |
|   Matched Rule: #music-drops (!rock)                                         |
|   Delivery State: FAILED (429 retry exhausted)   [↻ Retry Add to Spotify]    |
|   Local Audit Only: Msg ID 1319... | User ID 4592... (never sent to Spotify) |
+------------------------------------------------------------------------------+
```

- Built with `egui_extras::TableBuilder` (virtualized rows so thousands of submissions stay fast).
- Pagination / lazy loading in chunks (e.g., 200 rows per query page).
- **One-click Export:** Opens native OS Save File Dialog (`rfd` or Win32 dialog) to export either the current filtered view or the full history as **CSV** or **JSON**.
- **Retry button:** Appears whenever `spotify_add_state == 'FAILED'`.
- Clear privacy reminder label next to local Discord IDs (`Stored locally only — never sent to Spotify`).

---

### 2.4 Routing Rules
Visual rule builder for **1-to-1**, **Broadcast / Mirror**, and **Tag / Prefix** routing.

```text
+------------------------------------------------------------------------------+
| Routing Rules                     [↻ Refresh Playlists] [+ Create Playlist]  |
|                                                         [+ Add Channel Rule] |
+------------------------------------------------------------------------------+
| Channel: #music-drops (234567890123456789)   Last sync: 12:04 (LIVE)         |
| Mode: [PREFIX v]                                                             |
|   Priority 10 | Prefix: [!rock ]  -> [Community Rock      v] [● On] [Delete] |
|   Priority 20 | Prefix: [!chill]  -> [Late Night Chill    v] [● On] [Delete] |
|   Fallback    | (no/unknown tag)  -> [Community Mix       v] [● On] [Delete] |
|   [+ Add Prefix Rule]                                                        |
+------------------------------------------------------------------------------+
| Channel: #mirror-feed (345678901234567890)   Mode: [BROADCAST v]             |
|   [x] Community Mix      [x] Weekend Radio      [ ] Archive                  |
+------------------------------------------------------------------------------+
| Channel: #lofi-corner (456789012345678901)   Mode: [ONE_TO_ONE v]            |
|   Target Playlist: [Lo-Fi Study Beats v]                                     |
+------------------------------------------------------------------------------+
```

- **Playlist dropdown** populated from `playlist_cache` (`GET /v1/me/playlists`) with manual ID fallback option.
- **Create New Playlist modal:** Name, Description, Public/Private checkbox → calls `POST /v1/me/playlists`, updates `playlist_cache`, and selects the newly created playlist automatically.
- Inline validation warns if:
  - A `PREFIX` channel has no fallback playlist.
  - Two rules conflict on the same `(channel, prefix, target_playlist)`.
  - A prefix is missing or contains whitespace.

---

### 2.5 Settings (Tabbed)
Zero manual config file editing—every option is accessible in-app:

1. **Connections & Secrets**
   - Spotify `client_id`, masked `client_secret`, masked `refresh_token`, optional `market`, `[Test Connection]`.
   - Discord masked `bot_token`, `[Test Connection]`, copyable required intents/permissions checklist.
   - `approver_user_ids` list manager (add/remove Discord snowflakes with optional local label? Stored as snowflake list in `settings`).
   - Re-run `[Launch Setup Wizard]` button.
2. **Dedup & Privacy**
   - Sensitivity selector: `STRICT` / `BALANCED` / `LENIENT` with plain-language explanations of each tier.
   - Fuzzy threshold slider (enabled only in `LENIENT`, `0.80`–`0.99`).
   - Toggle: `Also check live Spotify playlist cache`.
   - Toggle: `Auto-delete member Discord message after queuing` (notes `Manage Messages` permission).
   - Toggle: `Reply to submissions in Discord`.
   - Toggle: `Ignore bot/webhook messages`.
   - Toggle: `Allow multiple Spotify links per message (up to 10)`.
   - Catch-Up settings: Enable on startup toggle + bootstrap policy (`Start from now` vs `Backfill last N`) + backfill limit input.
3. **Reply Templates**
   - Editor for every template event (see Section 4 below).
   - Clickable variable reference chips (clicking inserts `{variable}` at cursor or end).
   - **Live preview panel** rendered with sample track data (updates as you type).
   - `[Reset to Default]` button per template.
4. **Appearance & Accessibility**
   - Theme selector: `Dark`, `Light`, `High Contrast`.
   - Quick toggle: `High-Contrast Mode`.
   - UI Zoom Scale slider + presets: `100%`, `115%`, `125%`, `150%`, `175%`.
   - Close-to-tray toggle.
5. **Backup & Maintenance**
   - Display local SQLite path (`%LOCALAPPDATA%\CommunityPlaylistManager\playlist_history.db`) + `[Open Folder]`.
   - `[Export Config Backup (JSON)]` with checkbox `Include secrets (warning: plaintext)`.
   - `[Import Config Backup (JSON)]` with validation preview & confirmation dialog.
   - `[Refresh Playlist Item Cache]` (syncs `playlist_items_cache` via `GET /v1/playlists/{id}/items`).
   - `[Run Catch-Up Now]` button.

---

## 3. Accessibility Checklist

All UI screens must satisfy these requirements before Phase 3/4 sign-off:

- [ ] **`accesskit` enabled** in `eframe` features so Windows Narrator and NVDA read controls, roles, labels, and values properly.
- [ ] **Semantic names on icon-only controls:** Every icon button (reveal secret, delete rule, refresh, pause, contrast toggle) has an accessible label/name via `egui` widget response / `accesskit` metadata (`tooltip` + explicit accessible name).
- [ ] **Full keyboard navigation:**
  - `Tab` / `Shift+Tab` traverses every interactive control in logical top-to-bottom, left-to-right order.
  - `Enter` / `Space` activates buttons, checkboxes, and dropdowns; `Esc` closes modals/drawers.
  - Global view shortcuts: `Ctrl+1` (Approval Queue), `Ctrl+2` (History Log), `Ctrl+3` (Routing Rules), `Ctrl+4` (Settings), `Ctrl+Shift+R` (Run Catch-Up).
  - Queue triage shortcuts: `J`/`K` (navigate), `A` (approve), `R` (reject).
- [ ] **Visible focus rings:** High-visibility focus outline (2 px+ stroke) on focused widgets—never suppressed.
- [ ] **High-contrast theme:** Dedicated `HIGH_CONTRAST` palette meeting WCAG AA/AAA contrast ratios (`>= 7:1` for body text, `>= 4.5:1` for secondary text and buttons) with sharp borders.
- [ ] **Non-color-only state cues:** Every status badge, connection indicator, and duplicate reason pairs a distinct **text label + icon/symbol** with color.
- [ ] **Zoom scaling (`100%`–`175%`):** Driven via `egui::Context::set_pixels_per_point` / `set_zoom_factor`. Test every screen and modal at `100%`, `125%`, `150%`, and `175%` to ensure zero text truncation, overlapping controls, or unreachable buttons (wrap toolbars and use scroll areas!).
- [ ] **Live region / error clarity:** Validation errors, auth expirations, and test-connection results render inline near the relevant control with descriptive text (not just a transient toast).
- [ ] **Screen-reader manual test:** Walk First-Run Setup, Approval Queue approve/reject, History Log search/export, and Settings using Windows Narrator or NVDA before release.

---

## 4. Customizable Bot Reply Templates

Templates use simple `{placeholder}` substitution—**no scripting, no code execution, no HTML**. Unknown placeholders pass through literally. Notice that no member username or Discord account ID is included by default (or sent to Spotify).

### 4.1 Template Events & Defaults

| Settings Key | Trigger Event | Default Template |
| --- | --- | --- |
| `templates.track_added` | Clean track added to 1 playlist | `Added **{track_title}** by **{artist}** to **{playlist_name}**.` |
| `templates.multi_playlist_summary` | Track added to 2+ playlists (Broadcast/multi-prefix) | `Processed **{track_title}** by **{artist}** across {playlist_list}.` |
| `templates.duplicate_flagged` | Track flagged as suspected duplicate | `Possible duplicate for **{playlist_name}** ({duplicate_reason}): **{track_title}** by **{artist}** matches **{matched_title}** by **{matched_artist}**. Approvers can review below or in the desktop queue.` |
| `templates.duplicate_approved` | Duplicate approved (UI or Discord button) | `Approved and added **{track_title}** by **{artist}** to **{playlist_name}**.` |
| `templates.duplicate_rejected` | Duplicate rejected (UI or Discord button) | `Rejected **{track_title}** by **{artist}** for **{playlist_name}**.` |
| `templates.no_route_fallback` | Message had prefix/link with no matching rule & no fallback | `No playlist route matched `{prefix}` in this channel.` |
| `templates.spotify_error` | Spotify add failed after retries | `Could not add **{track_title}** to **{playlist_name}** right now ({error_summary}). Saved locally for retry.` |
| `templates.unauthorized_button` | Non-approver clicks Approve/Reject button | `You are not listed as an approver for this playlist manager.` |

### 4.2 Supported Template Variables

| Variable | Description | Example |
| --- | --- | --- |
| `{track_title}` *(or `{title}`)* | Spotify track title | `Dreams` |
| `{artist}` | Primary artist name | `Fleetwood Mac` |
| `{all_artists}` | Comma-separated artist names | `Fleetwood Mac` |
| `{album}` | Album name | `Rumours` |
| `{playlist_name}` *(or `{playlist}`)* | Target Spotify playlist display name | `Community Rock` |
| `{playlist_list}` | Comma-separated target playlist names (multi-playlist) | `Community Mix, Weekend Radio` |
| `{date}` | Submission date (`YYYY-MM-DD`) | `2026-12-19` |
| `{track_url}` | Canonical Spotify URL (query params stripped) | `https://open.spotify.com/track/...` |
| `{matched_title}` | Existing track title that triggered dedup | `Dreams - 2004 Remaster` |
| `{matched_artist}` | Existing primary artist that triggered dedup | `Fleetwood Mac` |
| `{duplicate_reason}` | Human-readable tier label | `ISRC match` / `Exact track ID` / `Title + Artist match` |
| `{prefix}` | Matched or attempted tag prefix | `!rock` |
| `{pending_count}` | Current number of pending approvals | `3` |
| `{error_summary}` | Sanitized error message (never contains secrets) | `Spotify rate limit reached` |

> Privacy note: Discord usernames/mentions are intentionally **omitted** from default templates so community submissions remain low-friction and privacy-preserving (especially when auto-delete is enabled).
