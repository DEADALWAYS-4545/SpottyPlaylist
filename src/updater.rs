use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::types::AvailableUpdate;

const CHECK_TIMEOUT_SECS: u64 = 12;
const DOWNLOAD_TIMEOUT_SECS: u64 = 120;

/// Built-in GitHub Releases API endpoint for stable releases.
pub const DEFAULT_UPDATER_MANIFEST_URL: &str =
    "https://api.github.com/repos/DEADALWAYS-4545/SpottyPlaylist/releases/latest";

/// Built-in GitHub Releases API list endpoint (used when Beta / Pre-release updates are enabled).
pub const DEFAULT_UPDATER_RELEASES_LIST_URL: &str =
    "https://api.github.com/repos/DEADALWAYS-4545/SpottyPlaylist/releases?per_page=20";

/// Permanent direct download URL for the standalone HTML setup guide (opened in the user's browser).
pub const SETUP_GUIDE_URL: &str =
    "https://github.com/DEADALWAYS-4545/SpottyPlaylist/releases/latest/download/SpottyPlaylist-Setup-Guide.html";

/// Release notes displayed in **Settings → Updates** for the current build.
pub const CURRENT_RELEASE_NOTES: &str = "\
• Fixed a bug where closing SpottyPlaylist with Minimize to Tray disabled could reopen the app after an in-app update.\n\
• Fixed missing square glyphs on update notification pills.\n\
• Prevented duplicate beta builds on stable Release commits.\n\n\
• Full Twitch support included: one-click browser sign-in (Broadcaster & Bot) in both Setup Wizard and Settings.\n\
• Twitch Channel Points auto-fetch + multi-reward & multi-command playlist rules.\n\
• Downloadable HTML Setup Guide (Install, Spotify, Discord Bot, Twitch, and Troubleshooting).\n\
• Silent Discord/Steam-style Update & Restart (no installer wizard box).\n\
• Permanent direct installer download link (SpottyPlaylist-Setup.exe) on GitHub Releases.\n\
• Automatic CRLF/LF SQLite migration checksum repair prevents startup crashes across builds.\n\
• Crash logger and native Windows error dialog catch fatal startup errors.\n\n\
• Pure-Rust native Windows app (zero HTML, zero WebView2, zero OpenSSL)\n\
• Spotify 2026 /items API with silent token refresh & rotation\n\
• Discord multi-channel routing (1:1, Broadcast, Tag prefixes) & downtime catch-up\n\
• Discord approval permissions: User IDs, Roles, Server Admins, and Usernames\n\
• Optional approver-only vs. public Discord button feedback toggle\n\
• 3-tier per-playlist duplicate detection with local SQLite history & CSV/JSON export\n\
• Local submitter & approver name logging (never sent to Spotify)\n\
• Windows DPAPI token encryption, single-instance guard & system tray background mode\n\
• Built-in GitHub Releases auto-updater with optional Beta / Pre-release channel";

/// Resolve the path to `update.log` inside the local SpottyPlaylist data folder.
pub fn update_log_path() -> PathBuf {
    crate::db::default_data_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("SpottyPlaylistUpdates"))
        .join("update.log")
}

/// Append a timestamped line to `%LOCALAPPDATA%\CommunityPlaylistManager\update.log`.
/// Never panics if the directory or file cannot be written.
pub fn append_update_log(message: &str) {
    let path = update_log_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        use std::io::Write;
        let ts = chrono::Utc::now().to_rfc3339();
        let _ = writeln!(file, "[{ts}] {message}");
    }
}

/// Return the custom update manifest URL if supplied, otherwise the built-in GitHub endpoint.
pub fn resolve_manifest_url(custom: &str) -> String {
    let trimmed = custom.trim();
    if trimmed.is_empty() {
        DEFAULT_UPDATER_MANIFEST_URL.to_string()
    } else {
        trimmed.to_string()
    }
}

/// Resolve the active update URL for either Stable or Beta channel.
pub fn resolve_manifest_url_for_channel(custom: &str, include_beta: bool) -> String {
    let trimmed = custom.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    if include_beta {
        DEFAULT_UPDATER_RELEASES_LIST_URL.to_string()
    } else {
        DEFAULT_UPDATER_MANIFEST_URL.to_string()
    }
}

/// Compare two version strings (`major.minor.patch[-prerelease]`, optional leading `v`/`V`).
/// Returns `true` if `candidate` is strictly newer than `current`.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => compare_semver(&cand, &cur) == Ordering::Greater,
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Option<String>,
}

fn parse_semver(raw: &str) -> Option<SemVer> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let without_build = trimmed.split('+').next()?;
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) => (c, Some(p.trim().to_ascii_lowercase()).filter(|s| !s.is_empty())),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

fn compare_semver(a: &SemVer, b: &SemVer) -> Ordering {
    let core = (a.major, a.minor, a.patch).cmp(&(b.major, b.minor, b.patch));
    if core != Ordering::Equal {
        return core;
    }
    match (&a.pre, &b.pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater, // 1.0.0 > 1.0.0-beta.1
        (Some(_), None) => Ordering::Less,    // 1.0.0-beta.1 < 1.0.0
        (Some(pa), Some(pb)) => compare_prerelease(pa, pb),
    }
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let mut ia = a.split('.');
    let mut ib = b.split('.');
    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(sa), Some(sb)) => {
                let ord = match (sa.parse::<u64>(), sb.parse::<u64>()) {
                    (Ok(na), Ok(nb)) => na.cmp(&nb),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => sa.cmp(sb),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// Parse either a simple SpottyPlaylist JSON manifest OR a single GitHub Release API response.
pub fn parse_update_manifest(json: &str) -> Result<AvailableUpdate, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("Invalid update manifest JSON: {e}"))?;

    // Format 1: Custom manifest JSON (`version`, `download_url`, optional `notes`, `sha256`, `published_at`)
    if value.get("version").is_some() && value.get("download_url").is_some() {
        let custom: CustomManifest = serde_json::from_value(value)
            .map_err(|e| format!("Invalid custom update manifest: {e}"))?;
        let version = custom.version.trim().trim_start_matches(['v', 'V']).to_string();
        if version.is_empty() || custom.download_url.trim().is_empty() {
            return Err("Update manifest is missing version or download_url".to_string());
        }
        return Ok(AvailableUpdate {
            version,
            notes: custom.notes.unwrap_or_default(),
            download_url: custom.download_url.trim().to_string(),
            sha256: custom
                .sha256
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty()),
            published_at: custom.published_at,
        });
    }

    // Format 2: Single GitHub Release API JSON (`tag_name`, `body`, `assets[]`)
    if value.get("tag_name").is_some() {
        let gh: GitHubRelease = serde_json::from_value(value)
            .map_err(|e| format!("Invalid GitHub release JSON: {e}"))?;
        return release_to_update(gh);
    }

    Err("Unrecognized update manifest format (expected custom JSON or GitHub Releases API)".to_string())
}

/// Parse a GitHub Releases API array (`.../releases`), honoring `include_beta`.
/// Always skips drafts; skips pre-releases unless `include_beta == true`.
/// Returns the highest-version valid release (with a `.exe` asset), if any.
pub fn parse_github_releases_list(
    json: &str,
    include_beta: bool,
) -> Result<Option<AvailableUpdate>, String> {
    let releases: Vec<GitHubRelease> =
        serde_json::from_str(json).map_err(|e| format!("Invalid GitHub releases list: {e}"))?;

    let mut best: Option<AvailableUpdate> = None;
    for rel in releases {
        if rel.draft {
            continue;
        }
        if rel.prerelease && !include_beta {
            continue;
        }
        let Ok(candidate) = release_to_update(rel) else {
            continue;
        };
        let replace = match &best {
            None => true,
            Some(prev) => is_newer_version(&prev.version, &candidate.version),
        };
        if replace {
            best = Some(candidate);
        }
    }
    Ok(best)
}

fn release_to_update(gh: GitHubRelease) -> Result<AvailableUpdate, String> {
    let version = gh.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    let asset = gh
        .assets
        .iter()
        .find(|a| {
            let name = a.name.to_ascii_lowercase();
            name.contains("setup") && name.ends_with(".exe")
        })
        .or_else(|| {
            gh.assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
        })
        .ok_or_else(|| "GitHub release contains no Windows .exe installer asset".to_string())?;

    let sha256 = gh.body.as_deref().and_then(extract_sha256_from_notes);

    Ok(AvailableUpdate {
        version,
        notes: gh.body.unwrap_or_default(),
        download_url: asset.browser_download_url.clone(),
        sha256,
        published_at: gh.published_at,
    })
}

fn extract_sha256_from_notes(notes: &str) -> Option<String> {
    for line in notes.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(pos) = lower.find("sha256") {
            let tail = &line[pos + 6..];
            let candidate = tail
                .trim_start_matches(|c: char| c == ':' || c == '-' || c.is_whitespace() || c == '`')
                .split(|c: char| !c.is_ascii_hexdigit())
                .next()
                .unwrap_or("");
            if candidate.len() == 64 {
                return Some(candidate.to_ascii_lowercase());
            }
        }
    }
    None
}

/// Verify that `bytes` match an expected lowercase/uppercase hex SHA-256 digest.
pub fn verify_sha256(bytes: &[u8], expected_hex: &str) -> Result<(), String> {
    let expected = expected_hex.trim().to_ascii_lowercase();
    if expected.len() != 64 || !expected.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Expected SHA-256 digest is not valid 64-character hex".to_string());
    }
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let actual = hex::encode(hasher.finalize());
    if actual != expected {
        return Err(format!(
            "Update SHA-256 mismatch (expected {expected}, got {actual})"
        ));
    }
    Ok(())
}

/// Fetch `manifest_url` (must be `https://`) and return `Some(update)` if newer.
pub async fn check_for_update(
    manifest_url: &str,
    current_version: &str,
) -> Result<Option<AvailableUpdate>, String> {
    check_for_update_with_channel(manifest_url, current_version, false).await
}

/// Check for updates supporting both Stable (`releases/latest`) and Beta (`releases` array).
pub async fn check_for_update_with_channel(
    manifest_url_override: &str,
    current_version: &str,
    include_beta: bool,
) -> Result<Option<AvailableUpdate>, String> {
    let url = resolve_manifest_url_for_channel(manifest_url_override, include_beta);
    append_update_log(&format!(
        "CHECK start: current=v{current_version} beta={include_beta} url={url}"
    ));
    if !url.starts_with("https://") {
        let msg = "Update manifest URL must use https://".to_string();
        append_update_log(&format!("CHECK error: {msg}"));
        return Err(msg);
    }

    let client = Client::builder()
        .timeout(Duration::from_secs(CHECK_TIMEOUT_SECS))
        .user_agent(concat!("SpottyPlaylist/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| {
            let msg = format!("Failed to build update HTTP client: {e}");
            append_update_log(&format!("CHECK error: {msg}"));
            msg
        })?;

    let resp = client
        .get(&url)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| {
            let msg = format!("Update check request failed: {e}");
            append_update_log(&format!("CHECK error: {msg}"));
            msg
        })?;

    if !resp.status().is_success() {
        let status = resp.status();
        let msg = if status == reqwest::StatusCode::NOT_FOUND {
            "No published release found on GitHub yet.".to_string()
        } else {
            format!("Update server returned HTTP {status}")
        };
        append_update_log(&format!("CHECK error: HTTP {status} ({msg})"));
        return Err(msg);
    }

    let body = resp.text().await.map_err(|e| {
        let msg = format!("Failed to read update manifest: {e}");
        append_update_log(&format!("CHECK error: {msg}"));
        msg
    })?;

    let trimmed = body.trim_start();
    let candidate = if trimmed.starts_with('[') {
        parse_github_releases_list(&body, include_beta)?
    } else {
        Some(parse_update_manifest(&body)?)
    };

    match candidate {
        Some(update) if is_newer_version(current_version, &update.version) => {
            append_update_log(&format!(
                "CHECK found update: v{} (url={})",
                update.version, update.download_url
            ));
            Ok(Some(update))
        }
        Some(other) => {
            append_update_log(&format!(
                "CHECK up to date: current=v{current_version} latest=v{}",
                other.version
            ));
            Ok(None)
        }
        None => {
            append_update_log("CHECK up to date: no matching release found");
            Ok(None)
        }
    }
}

/// Download an update installer over HTTPS, verify optional SHA-256, and save into `dest_dir`.
pub async fn download_and_verify_update(
    update: &AvailableUpdate,
    dest_dir: &Path,
) -> Result<PathBuf, String> {
    append_update_log(&format!(
        "DOWNLOAD start: v{} url={}",
        update.version, update.download_url
    ));
    if !update.download_url.starts_with("https://") {
        let msg = "Update download URL must use https://".to_string();
        append_update_log(&format!("DOWNLOAD error: {msg}"));
        return Err(msg);
    }
    std::fs::create_dir_all(dest_dir).map_err(|e| {
        let msg = format!("Failed to prepare update directory: {e}");
        append_update_log(&format!("DOWNLOAD error: {msg}"));
        msg
    })?;

    let client = Client::builder()
        .timeout(Duration::from_secs(DOWNLOAD_TIMEOUT_SECS))
        .user_agent(concat!("SpottyPlaylist/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| {
            let msg = format!("Failed to build download client: {e}");
            append_update_log(&format!("DOWNLOAD error: {msg}"));
            msg
        })?;

    let resp = client
        .get(&update.download_url)
        .send()
        .await
        .map_err(|e| {
            let msg = format!("Update download failed: {e}");
            append_update_log(&format!("DOWNLOAD error: {msg}"));
            msg
        })?;

    if !resp.status().is_success() {
        let msg = format!("Download failed with HTTP {}", resp.status());
        append_update_log(&format!("DOWNLOAD error: {msg}"));
        return Err(msg);
    }

    let bytes = resp.bytes().await.map_err(|e| {
        let msg = format!("Failed reading update installer bytes: {e}");
        append_update_log(&format!("DOWNLOAD error: {msg}"));
        msg
    })?;
    append_update_log(&format!("DOWNLOAD received {} bytes", bytes.len()));

    if let Some(expected_sha) = update.sha256.as_deref() {
        if let Err(err) = verify_sha256(&bytes, expected_sha) {
            append_update_log(&format!("VERIFY error: {err}"));
            return Err(err);
        }
        append_update_log(&format!("VERIFY ok: sha256={expected_sha}"));
    } else {
        append_update_log("VERIFY skipped: release notes had no matching SHA-256");
    }

    let safe_version: String = update
        .version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
        .collect();
    let filename = format!("SpottyPlaylist-Update-{safe_version}.exe");
    let dest_path = dest_dir.join(filename);

    std::fs::write(&dest_path, &bytes).map_err(|e| {
        let msg = format!("Failed saving update installer: {e}");
        append_update_log(&format!("DOWNLOAD error: {msg}"));
        msg
    })?;
    append_update_log(&format!("DOWNLOAD saved: {}", dest_path.display()));

    Ok(dest_path)
}

/// Returns `true` if `url` points to a Setup installer executable (vs. a standalone portable `.exe`).
pub fn is_setup_installer_url(url: &str) -> bool {
    let filename = url
        .split('?')
        .next()
        .unwrap_or(url)
        .rsplit('/')
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase();
    filename.contains("setup") || filename.contains("installer")
}

/// Returns `true` if `exe_path` resides in `Program Files` / `Program Files (x86)` (requires UAC elevation).
pub fn install_path_requires_elevation(exe_path: &Path) -> bool {
    let lower = exe_path.to_string_lossy().to_ascii_lowercase();
    lower.contains(r"\program files\") || lower.contains(r"\program files (x86)\")
}

/// Escape a literal string for safe embedding inside a PowerShell single-quoted literal.
pub fn ps_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// Build the detached PowerShell script (`apply_update.ps1`) for Discord/Steam-style silent updates:
/// 1. Logs every step to `%LOCALAPPDATA%\CommunityPlaylistManager\update.log`.
/// 2. Waits up to 20s for the exiting SpottyPlaylist PID to release `AppMutex` and file locks.
/// 3. Runs Inno Setup silently (`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /SPOTTYUPDATE=1 /CLOSEAPPLICATIONS /LOG=...`)
///    using `-Verb RunAs` automatically when updating an all-users `Program Files` install,
///    OR swaps a portable `.exe` atomically with `.old` rollback.
/// 4. On failure, displays a native Windows error popup with the exit code and log path.
/// 5. Ensures SpottyPlaylist is relaunched cleanly (without double-launching if Inno Setup already started it).
pub fn build_silent_update_script(
    asset_path: &Path,
    current_exe: &Path,
    current_pid: u32,
    is_setup_installer: bool,
    log_dir: &Path,
) -> String {
    let asset_q = ps_single_quote(&asset_path.to_string_lossy());
    let exe_q = ps_single_quote(&current_exe.to_string_lossy());
    let log_dir_q = ps_single_quote(&log_dir.to_string_lossy());
    let inno_log_q = ps_single_quote(&log_dir.join("inno_update.log").to_string_lossy());
    let update_log_q = ps_single_quote(&log_dir.join("update.log").to_string_lossy());
    let backup_q = ps_single_quote(&format!("{}.old", current_exe.to_string_lossy()));
    let needs_uac = install_path_requires_elevation(current_exe);

    let apply_block = if is_setup_installer {
        format!(
            r#"    $innoLog = {inno_log_q}
    $setupArgs = @(
        '/VERYSILENT',
        '/SUPPRESSMSGBOXES',
        '/NORESTART',
        '/SP-',
        '/SPOTTYUPDATE=1',
        '/CLOSEAPPLICATIONS',
        ('/LOG="' + $innoLog + '"')
    )
    $isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    $useRunAs = ${needs_uac} -and (-not $isAdmin)
    Write-UpdateLog ("Running silent setup: args=" + ($setupArgs -join ' ') + " isAdmin=$isAdmin useRunAs=$useRunAs")
    # IMPORTANT: Do NOT use `Start-Process -Wait`! In PowerShell, `-Wait` waits for the entire
    # child process tree — including the relaunched SpottyPlaylist.exe — which keeps this helper
    # alive until the user closes the app and then erroneously relaunches it!
    # `$proc.WaitForExit(ms)` waits strictly for the Setup process itself.
    if ($useRunAs) {{
        $proc = Start-Process -FilePath $asset -ArgumentList $setupArgs -Verb RunAs -PassThru
    }} else {{
        $proc = Start-Process -FilePath $asset -ArgumentList $setupArgs -PassThru
    }}
    if (-not $proc.WaitForExit(120000)) {{
        $updateFailed = $true
        $failureMsg = "SpottyPlaylist silent update timed out after 120s.`n`nLogs:`n$updateLog`n$innoLog"
        Write-UpdateLog "Silent setup timed out after 120s (pid=$($proc.Id))"
    }} else {{
        $proc.Refresh()
        $code = $proc.ExitCode
        Write-UpdateLog "Silent setup finished with exit code: $code"
        if ($code -ne 0) {{
            $updateFailed = $true
            $failureMsg = "SpottyPlaylist silent update exited with code $code.`n`nLogs:`n$updateLog`n$innoLog"
        }} else {{
            Remove-Item -Path $asset -Force -ErrorAction SilentlyContinue
            foreach ($rk in @(
                'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{{B3F5E4A1-8E6C-4C1B-9A2D-7F1E4C9B8A30}}_is1',
                'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{{B3F5E4A1-8E6C-4C1B-9A2D-7F1E4C9B8A30}}_is1'
            )) {{
                if (Test-Path $rk) {{
                    $loc = (Get-ItemProperty -Path $rk -Name InstallLocation -ErrorAction SilentlyContinue).InstallLocation
                    if ($loc) {{
                        $candidate = Join-Path $loc 'SpottyPlaylist.exe'
                        if (Test-Path $candidate) {{
                            $relaunchExe = $candidate
                            break
                        }}
                    }}
                }}
            }}
            Write-UpdateLog "Silent setup succeeded; relaunch target=$relaunchExe"
        }}
    }}"#
        )
    } else {
        format!(
            r#"    Remove-Item -Path {backup_q} -Force -ErrorAction SilentlyContinue
    Move-Item -Path $exe -Destination {backup_q} -Force
    try {{
        Move-Item -Path $asset -Destination $exe -Force
        Remove-Item -Path {backup_q} -Force -ErrorAction SilentlyContinue
        Write-UpdateLog "Portable exe swapped cleanly"
    }} catch {{
        if (Test-Path {backup_q}) {{
            Move-Item -Path {backup_q} -Destination $exe -Force -ErrorAction SilentlyContinue
        }}
        throw
    }}"#
        )
    };

    format!(
        r#"$ErrorActionPreference = 'Stop'
$logDir = {log_dir_q}
$updateLog = {update_log_q}
$asset = {asset_q}
$exe = {exe_q}
$relaunchExe = $exe
$updateFailed = $false
$failureMsg = ''

New-Item -ItemType Directory -Path $logDir -Force | Out-Null
function Write-UpdateLog([string]$msg) {{
    $ts = (Get-Date).ToUniversalTime().ToString('o')
    Add-Content -Path $updateLog -Value "[$ts] [HELPER] $msg" -Encoding UTF8
}}
function Show-UpdatePopup([string]$msg) {{
    try {{
        $wshell = New-Object -ComObject WScript.Shell
        [void]$wshell.Popup($msg, 0, 'SpottyPlaylist Update Error', 16)
    }} catch {{
        Write-UpdateLog ("Popup failed: " + $_.Exception.Message)
    }}
}}

$assetSize = if (Test-Path $asset) {{ (Get-Item $asset).Length }} else {{ -1 }}
Write-UpdateLog "Helper started (ps=$($PSVersionTable.PSVersion) helperPid=$PID waitPid={current_pid} setup={is_setup_installer} assetSize=$assetSize)"
Write-UpdateLog "Asset=$asset TargetExe=$exe"

$deadline = (Get-Date).AddSeconds(20)
$waited = $false
while ((Get-Date) -lt $deadline) {{
    if (-not (Get-Process -Id {current_pid} -ErrorAction SilentlyContinue)) {{ break }}
    $waited = $true
    Start-Sleep -Milliseconds 200
}}
if (Get-Process -Id {current_pid} -ErrorAction SilentlyContinue) {{
    Write-UpdateLog "WARNING: PID {current_pid} still running after 20s wait"
}} else {{
    Write-UpdateLog "Previous PID {current_pid} exited (waited=$waited)"
}}
Start-Sleep -Milliseconds 300

try {{
{apply_block}
}} catch {{
    $updateFailed = $true
    $failureMsg = "SpottyPlaylist update failed: $($_.Exception.Message)`n`nLog: $updateLog"
    Write-UpdateLog ("EXCEPTION: " + $_.Exception.Message)
    if ($_.ScriptStackTrace) {{
        Write-UpdateLog ("STACK: " + $_.ScriptStackTrace)
    }}
}} finally {{
    if ($updateFailed -and $failureMsg -ne '') {{
        Show-UpdatePopup $failureMsg
    }}
    # Give Inno Setup's runasoriginaluser [Run] entry a moment so we never double-launch.
    $alreadyRunning = $false
    if (${is_setup_installer} -and (-not $updateFailed)) {{
        for ($i = 0; $i -lt 10; $i++) {{
            if (Get-Process -Name 'SpottyPlaylist' -ErrorAction SilentlyContinue) {{
                $alreadyRunning = $true
                break
            }}
            Start-Sleep -Milliseconds 250
        }}
    }}
    if ($alreadyRunning) {{
        Write-UpdateLog "SpottyPlaylist already relaunched by installer"
    }} elseif (Test-Path $relaunchExe) {{
        Write-UpdateLog "Relaunching $relaunchExe"
        Start-Process -FilePath $relaunchExe
    }} else {{
        Write-UpdateLog "ERROR: relaunch target missing: $relaunchExe"
    }}
}}
"#
    )
}

/// Write `apply_update.ps1` and spawn it silently with `CREATE_NO_WINDOW` (never combined
/// with `DETACHED_PROCESS`). Logs every diagnostic step to `update.log`.
pub fn launch_silent_update_and_relaunch(
    asset_path: &Path,
    download_url: &str,
) -> Result<(), String> {
    if !asset_path.exists() {
        let msg = "Downloaded update file does not exist".to_string();
        append_update_log(&format!("LAUNCH error: {msg}"));
        return Err(msg);
    }
    let current_exe = std::env::current_exe().map_err(|e| {
        let msg = format!("Failed to locate current executable: {e}");
        append_update_log(&format!("LAUNCH error: {msg}"));
        msg
    })?;
    let log_dir = crate::db::default_data_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("SpottyPlaylistUpdates"));
    let is_setup = is_setup_installer_url(download_url);

    let script = build_silent_update_script(
        asset_path,
        &current_exe,
        std::process::id(),
        is_setup,
        &log_dir,
    );

    let helper_dir = asset_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| std::env::temp_dir().join("SpottyPlaylistUpdates"));
    let _ = std::fs::create_dir_all(&helper_dir);
    let script_path = helper_dir.join("apply_update.ps1");

    // Write UTF-8 with BOM so Windows PowerShell 5.1 reads Unicode paths cleanly.
    let mut script_bytes = vec![0xEF, 0xBB, 0xBF];
    script_bytes.extend_from_slice(script.as_bytes());
    std::fs::write(&script_path, &script_bytes).map_err(|e| {
        let msg = format!("Failed writing update helper script: {e}");
        append_update_log(&format!("LAUNCH error: {msg}"));
        msg
    })?;

    append_update_log(&format!(
        "LAUNCH helper: pid={} exe={} asset={} is_setup={} needs_uac={} script={}",
        std::process::id(),
        current_exe.display(),
        asset_path.display(),
        is_setup,
        install_path_requires_elevation(&current_exe),
        script_path.display(),
    ));

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;

        // IMPORTANT: Do NOT combine CREATE_NO_WINDOW with DETACHED_PROCESS — Win32 documents
        // them as mutually exclusive and combining them can prevent execution.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let child = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&script_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| {
                let msg = format!("Failed to start silent updater: {e}");
                append_update_log(&format!("LAUNCH error: {msg}"));
                msg
            })?;

        append_update_log(&format!("LAUNCH spawned helper pid={}", child.id()));
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = script_path;
        Err("Silent self-update is only supported on Windows".to_string())
    }
}

/// Legacy wrapper kept for API compatibility; delegates to the silent updater.
pub fn launch_installer(path: &Path) -> Result<(), String> {
    launch_silent_update_and_relaunch(path, &path.to_string_lossy())
}

#[derive(Deserialize)]
struct CustomManifest {
    version: String,
    download_url: String,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
}
