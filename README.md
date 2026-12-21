# SpottyPlaylist

A **pure-Rust native Windows desktop application** (`eframe` / `egui`, GPU-rendered, zero HTML, zero WebView2, zero OpenSSL) that turns **Discord** track links, **Twitch Channel Points**, and **Twitch chat commands** into curated, privacy-preserving **Spotify** playlists.

---

## Download (Windows 64-bit)

**[⬇ Download SpottyPlaylist (Latest Windows Installer)](https://github.com/DEADALWAYS-4545/SpottyPlaylist/releases/latest/download/SpottyPlaylist-Setup.exe)**

- **[All Versions & Beta Releases](https://github.com/DEADALWAYS-4545/SpottyPlaylist/releases)** — browse every stable release and beta pre-release.
- **[Download Setup Guide (HTML)](https://github.com/DEADALWAYS-4545/SpottyPlaylist/releases/latest/download/SpottyPlaylist-Setup-Guide.html)** — step-by-step instructions for installing SpottyPlaylist, setting up **Spotify**, creating a **Discord Bot**, and connecting **Twitch** (also viewable in the repo at [`docs/SETUP_GUIDE.html`](docs/SETUP_GUIDE.html) and bundled offline inside the install folder).
- Supports **Install**, **Update** (keeps all songs, settings, and logins), **Repair** (restores clean binaries & shortcuts), and **Uninstall** (asks before deleting local data).
- Zero external dependencies — no WebView2, OpenSSL, or extra runtimes required.

Verify a downloaded installer in PowerShell:

```powershell
Get-FileHash -Algorithm SHA256 .\SpottyPlaylist-Setup.exe
```

### Automatic In-App Updates (Stable & Beta)
SpottyPlaylist checks GitHub Releases automatically on startup — no setup required. When a newer build is available, click **Update & Restart** to download, verify its SHA-256 checksum, apply the update silently, and relaunch automatically (no installer wizard).

Want early features before stable releases? Enable **Include Beta / Pre-release updates** in **Settings → Updates**.

---

## Key Features

- **100% In-App Configuration:** 5-step First-Run Setup Wizard (**Spotify → Discord Bot → Twitch → First Route → Preferences**), dedicated platform tabs (**Spotify**, **Discord**, **Twitch**), collapsible sidebar with custom vector icons, debounced auto-save, and a compact floating bottom-right **Save & Apply Settings** pill — zero `config.toml` or `.env` files to edit.
- **Privacy & Anonymity:** Only the host Spotify account touches Spotify playlists. Member Discord/Twitch user IDs and display names are stored strictly locally in SQLite (never sent to Spotify). Optional auto-delete removes a user's Discord message only *after* the reply/queue step succeeds.
- **Spotify 2026 `/items` API & Silent Auth:** Direct `reqwest` (`rustls-tls`) REST integration using silent background `refresh_token` exchange (with atomic rotation persistence) and Spotify's updated `/v1/playlists/{playlist_id}/items` endpoint (batched up to 100 URIs).
- **Discord Mapping & Flexible Approvals:**
  - 1-to-1 channel-to-playlist, Broadcast/Mirror (one channel → multiple playlists), and Tag/Prefix routing (`!rock`, `!chill`) with fallback playlist.
  - Approve/reject duplicates from the Windows app OR Discord buttons — authorized by **Server Administrators**, **Role IDs**, **Usernames/Display Names**, or **User IDs**.
  - Toggle **Approver-only Discord feedback** (ephemeral admin-only vs. public channel message showing who approved/rejected).
- **Twitch One-Click Login & Multi-Rule Mapping:**
  - Built-in **Sign in with Twitch** browser login (OAuth 2.0 PKCE loopback — no Client Secret, no tokens to copy), available directly in both the Setup Wizard and **Settings → Twitch**.
  - Separate **Broadcaster Account** (for Channel Points) and optional **Bot Account** (for `!sr` chat replies).
  - **Auto-fetch Channel Points rewards** with cost & text-input check, **multiple reward rules**, and **multiple chat command rules**, each mapped to **one or more Spotify playlists**.
- **3-Tier Per-Playlist Duplicate Detection:** Exact `track_id`, `ISRC`, and normalized `title + primary artist` (`STRICT` / `BALANCED` / `LENIENT`), checked against both local history and synced `playlist_items_cache`.
- **Downtime Catch-Up:** Per-channel `GetMessages::after` watermark tracking with `START_FROM_NOW` default bootstrap and `BACKFILL_LAST_N` option.
- **Allowlisted `spotify.link` Short-Link Resolver:** Strict host allowlisting, 4s timeout, and 3-hop redirect cap.
- **Reliability & Safe Upgrades:** Automatic CRLF/LF SQLite migration checksum repair (zero data loss across Windows/CI builds), bounded shutdown with exit watchdog, and native error dialog + `crash.log` diagnostics.
- **Windows DPAPI Secret Encryption:** Protects stored tokens/secrets at rest using Windows DPAPI (`dpapi:v1:`), with a Settings toggle to migrate back to plaintext when moving databases across PCs.
- **Accessibility & System Tray:** AccessKit labels, keyboard shortcuts (`Tab`, `Ctrl+1..4`, `J`/`K`/`A`/`R`), Dark/Light/High-Contrast themes, single-instance guard, and minimize-to-tray background mode.

---

## Release Workflow (GitHub Actions)

[`.github/workflows/release.yml`](.github/workflows/release.yml) builds and publishes Windows installers automatically:

- **Beta channel:** Every push to `main` publishes a pre-release (`v<major>.<minor>.<patch+1>-beta.<run_number>`).
- **Stable channel:** Pushing a version tag like `v0.1.2` publishes the **Latest Stable Release**.

---

## Building from Source (Windows)

### Prerequisites
- Rust toolchain via [rustup](https://rustup.rs/)
- Visual Studio Build Tools with **Desktop development with C++** (`link.exe`, `rc.exe`)
- Optional for installer packaging: [Inno Setup 6](https://jrsoftware.org/isinfo.php) (`winget install JRSoftware.InnoSetup`)

### Commands

```powershell
cargo check --all-targets
cargo clippy --all-targets -- -D warnings
cargo test
cargo tree -i openssl-sys
cargo tree -i native-tls

# Standalone release binary (no console window)
cargo build --release

# Build installer + SHA-256 checksum into dist\
.\scripts\build-installer.ps1
```

Outputs:
- `target\release\SpottyPlaylist.exe` — standalone portable executable with embedded icon
- `dist\SpottyPlaylist-Setup-<version>.exe` — 64-bit Windows installer (Install / Update / Repair / Uninstall)
- `dist\SpottyPlaylist-Setup.exe` — versionless copy for the permanent latest download link
- `dist\SpottyPlaylist-Setup-Guide.html` — standalone HTML Setup Guide
- `dist\SpottyPlaylist-Setup-<version>.exe.sha256`

---

## Data Directory & Portability

All local state stays strictly on your computer:

```text
%LOCALAPPDATA%\CommunityPlaylistManager\playlist_history.db
```

- Open it quickly via **Settings → Security & Data → Open Data Folder**.
- Export history anytime via **History Log → Export CSV / Export JSON** (includes local submitter & approver names).
- Export or import configuration backups via **Settings → Security & Data → Export / Import Backup JSON** (secrets excluded by default unless opted in).
- Before moving `playlist_history.db` to another PC or Windows user account, turn off **Encrypt stored tokens with Windows DPAPI** in **Settings → Security & Data** and click **Save & Apply Settings**.
- See [`docs/windows-update-test.md`](docs/windows-update-test.md) for the manual Windows update regression checklist.
