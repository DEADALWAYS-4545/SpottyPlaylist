# SpottyPlaylist

A **pure-Rust native Windows desktop application** (`eframe` / `egui`, GPU-rendered, zero HTML, zero WebView2, zero OpenSSL) that turns Discord track links into curated, privacy-preserving Spotify playlists.

---

## Key Features

- **100% In-App Configuration:** First-Run Setup Wizard and tabbed Settings UI—no `config.toml` or `.env` files to edit.
- **Privacy & Anonymity:** Only the host Spotify account touches Spotify playlists. Member Discord user IDs remain strictly local in SQLite and are never sent to Spotify or included in public replies. Optional auto-delete removes the user's Discord message only *after* the reply/queue step succeeds.
- **Silent Spotify Auth & 2026 `/items` API:** Direct `reqwest` (`rustls-tls`) REST integration using silent background `refresh_token` exchange (with atomic rotation persistence) and Spotify's updated `/v1/playlists/{playlist_id}/items` endpoint (batched up to 100 URIs).
- **Allowlisted `spotify.link` Short-Link Resolver:** Optionally expands `spotify.link/...` URLs with strict host allowlisting, 4-second timeout, and a 3-hop redirect cap—never follows arbitrary external domains.
- **Flexible Routing:** 1-to-1 channel-to-playlist, Broadcast/Mirror (one channel → multiple playlists), and Tag/Prefix routing (`!rock`, `!chill`) with fallback playlist.
- **3-Tier Per-Playlist Duplicate Detection:** Exact `track_id`, `ISRC`, and normalized `title + primary artist` (with `STRICT` / `BALANCED` / `LENIENT` presets), checked against both local history and synced `playlist_items_cache`.
- **Interactive Approval Queue:** Suspected duplicates can be approved or rejected from either the Windows app OR Discord buttons (restricted to `approver_user_ids`), guarded by an atomic SQL transition preventing double-adds.
- **Downtime Catch-Up:** Per-channel `GetMessages::after` watermark tracking with `START_FROM_NOW` default bootstrap and `BACKFILL_LAST_N` option.
- **Windows DPAPI Secret Encryption:** Protects stored bot tokens, client secrets, and refresh tokens at rest using Windows DPAPI (`dpapi:v1:`), with a Settings toggle to migrate back to plaintext if moving the database between machines.
- **Accessibility & System Tray:** AccessKit labels, keyboard navigation (`Tab`, `Ctrl+1..4`, `J`/`K`/`A`/`R`), WCAG AAA High-Contrast theme toggle, `100%`–`175%` UI zoom, and minimize-to-tray background operation.

---

## Building from Source (Windows)

### Prerequisites
- Rust toolchain via [rustup](https://rustup.rs/)
- Visual Studio Build Tools with **Desktop development with C++** (`link.exe`)

*(No OpenSSL, Node.js, or WebView2 runtime required.)*

### Commands

```powershell
# Verify compilation, lints, tests, and rustls-only TLS dependency graph
cargo check --all-targets
cargo clippy --all-targets -- -D warnings
cargo test
cargo tree -i openssl-sys
cargo tree -i native-tls

# Build the standalone Windows release executable
cargo build --release
```

### Release Binary Location
```text
target\release\SpottyPlaylist.exe
```

Release builds use `#![windows_subsystem = "windows"]` so launching the `.exe` opens the GUI directly with **no stray console window**. You can copy `SpottyPlaylist.exe` anywhere on Windows (no extra DLLs, config files, or installers needed).

### Building the Windows Installer (Inno Setup 6)

Prerequisites: [Inno Setup 6](https://jrsoftware.org/isinfo.php) (`winget install JRSoftware.InnoSetup`).

```powershell
# Builds release binary, compiles installer, and writes SHA-256 checksum
.\scripts\build-installer.ps1

# Or reuse an already-built target\release\SpottyPlaylist.exe
.\scripts\build-installer.ps1 -SkipBuild
```

Output:
- `dist\SpottyPlaylist-Setup-<version>.exe` (64-bit Windows installer, default `{autopf}\SpottyPlaylist`, Start Menu shortcut + optional Desktop shortcut, detects running `SpottyPlaylist.exe` via `AppMutex=Local\SpottyPlaylist_SingleInstance`).
- `dist\SpottyPlaylist-Setup-<version>.exe.sha256`

To verify a shared installer download on Windows:

```powershell
Get-FileHash -Algorithm SHA256 .\SpottyPlaylist-Setup-<version>.exe
```

Uninstalling from **Apps & Features** preserves `%LOCALAPPDATA%\CommunityPlaylistManager\` by default (only deletes local history/settings/tokens if you explicitly confirm in the interactive prompt).

---

## Data Directory & Portability

All local state is stored in:

```text
%LOCALAPPDATA%\CommunityPlaylistManager\playlist_history.db
```

- Use **Settings → Backup & Data → Open Data Folder** to inspect the database directly in File Explorer.
- Export song history anytime via **History Log → Export CSV / Export JSON**.
- Export or import configuration backups via **Settings → Backup & Data → Export / Import Backup JSON** (secrets are excluded by default unless opted in).
- Before moving `playlist_history.db` to another PC or Windows user account, uncheck **Encrypt stored tokens with Windows DPAPI** in **Settings → Backup & Data** and click **Save Settings** to migrate secrets to plaintext automatically.

---

## First-Run Checklist

1. **Spotify Credentials:** Developer App Client ID, Client Secret, and a pre-authorized `refresh_token` granting `playlist-read-private`, `playlist-read-collaborative`, `playlist-modify-public`, and `playlist-modify-private`.
2. **Discord Bot:** Enable the privileged **`MESSAGE_CONTENT`** intent in the Discord Developer Portal, invite your bot with `View Channel`, `Read Message History`, `Send Messages`, and `Embed Links` (plus `Manage Messages` only if enabling Auto-Delete).
3. Launch `SpottyPlaylist.exe` — the 4-step **First-Run Setup Wizard** handles everything inside the app.
