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

/// Release notes displayed in **Settings → Updates** for the current version (`v0.1.0`).
pub const CURRENT_RELEASE_NOTES: &str = "\
• Pure-Rust native Windows app (zero HTML, zero WebView2, zero OpenSSL)\n\
• Spotify 2026 /items API with silent token refresh & rotation\n\
• Discord multi-channel routing (1:1, Broadcast, Tag prefixes) & downtime catch-up\n\
• Discord approval permissions: User IDs, Roles, Server Admins, and Usernames\n\
• Optional approver-only vs. public Discord button feedback toggle\n\
• Twitch one-click browser login (PKCE) with separate Broadcaster & Bot accounts\n\
• Twitch Channel Points auto-fetch + multi-reward & multi-command playlist rules\n\
• 3-tier per-playlist duplicate detection with local SQLite history & CSV/JSON export\n\
• Local submitter & approver name logging (never sent to Spotify)\n\
• Windows DPAPI token encryption, single-instance guard & system tray background mode\n\
• Built-in GitHub Releases auto-updater with optional Beta / Pre-release channel";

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

/// Returns `true` when the running binary is outside `Program Files` (portable/dev layout).
pub fn is_portable_install() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let lower = exe.to_string_lossy().to_ascii_lowercase();
    !(lower.contains(r"\program files\") || lower.contains(r"\program files (x86)\"))
}

fn release_to_update(gh: GitHubRelease) -> Result<AvailableUpdate, String> {
    release_to_update_for_mode(gh, is_portable_install())
}

fn release_to_update_for_mode(
    gh: GitHubRelease,
    prefer_portable: bool,
) -> Result<AvailableUpdate, String> {
    let version = gh.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    let find_setup = || {
        gh.assets.iter().find(|a| {
            let name = a.name.to_ascii_lowercase();
            (name.contains("setup") || name.contains("installer")) && name.ends_with(".exe")
        })
    };
    let find_portable = || {
        gh.assets.iter().find(|a| {
            let name = a.name.to_ascii_lowercase();
            name.ends_with(".exe") && !name.contains("setup") && !name.contains("installer")
        })
    };

    let asset = if prefer_portable {
        find_portable().or_else(find_setup)
    } else {
        find_setup().or_else(find_portable)
    }
    .ok_or_else(|| "GitHub release contains no Windows .exe installer asset".to_string())?;

    let is_setup = is_setup_installer_url(&asset.browser_download_url);
    let sha256 = gh
        .body
        .as_deref()
        .and_then(|notes| extract_sha256_for_asset(notes, is_setup));

    Ok(AvailableUpdate {
        version,
        notes: gh.body.unwrap_or_default(),
        download_url: asset.browser_download_url.clone(),
        sha256,
        published_at: gh.published_at,
    })
}

fn extract_sha256_for_asset(notes: &str, is_setup: bool) -> Option<String> {
    for line in notes.lines() {
        let lower = line.trim_start().to_ascii_lowercase();
        let is_portable_line = lower.starts_with("portable-sha256")
            || lower.starts_with("portable sha256");
        if is_setup && is_portable_line {
            continue;
        }
        if !is_setup && !is_portable_line {
            continue;
        }
        if let Some(pos) = lower.find("sha256") {
            let trimmed = line.trim_start();
            let tail = &trimmed[pos + 6..];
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
    if !url.starts_with("https://") {
        return Err("Update manifest URL must use https://".to_string());
    }

    let client = Client::builder()
        .timeout(Duration::from_secs(CHECK_TIMEOUT_SECS))
        .user_agent(concat!("SpottyPlaylist/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("Failed to build update HTTP client: {e}"))?;

    let resp = client
        .get(&url)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("Update check request failed: {e}"))?;

    if !resp.status().is_success() {
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Err("No published release found on GitHub yet.".to_string());
        }
        return Err(format!("Update server returned HTTP {}", resp.status()));
    }

    let body = resp
        .text()
        .await
        .map_err(|e| format!("Failed to read update manifest: {e}"))?;

    let trimmed = body.trim_start();
    let candidate = if trimmed.starts_with('[') {
        parse_github_releases_list(&body, include_beta)?
    } else {
        Some(parse_update_manifest(&body)?)
    };

    match candidate {
        Some(update) if is_newer_version(current_version, &update.version) => Ok(Some(update)),
        _ => Ok(None),
    }
}

/// Download an update installer over HTTPS, verify optional SHA-256, and save into `dest_dir`.
pub async fn download_and_verify_update(
    update: &AvailableUpdate,
    dest_dir: &Path,
) -> Result<PathBuf, String> {
    if !update.download_url.starts_with("https://") {
        return Err("Update download URL must use https://".to_string());
    }
    std::fs::create_dir_all(dest_dir)
        .map_err(|e| format!("Failed to prepare update directory: {e}"))?;

    let client = Client::builder()
        .timeout(Duration::from_secs(DOWNLOAD_TIMEOUT_SECS))
        .user_agent(concat!("SpottyPlaylist/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("Failed to build download client: {e}"))?;

    let resp = client
        .get(&update.download_url)
        .send()
        .await
        .map_err(|e| format!("Update download failed: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Download failed with HTTP {}", resp.status()));
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Failed reading update installer bytes: {e}"))?;

    if let Some(expected_sha) = update.sha256.as_deref() {
        verify_sha256(&bytes, expected_sha)?;
    }

    let safe_version: String = update
        .version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
        .collect();
    let filename = format!("SpottyPlaylist-Update-{safe_version}.exe");
    let dest_path = dest_dir.join(filename);

    std::fs::write(&dest_path, &bytes)
        .map_err(|e| format!("Failed saving update installer: {e}"))?;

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

/// Escape a literal string for safe embedding inside a PowerShell single-quoted literal.
pub fn ps_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// Build the detached PowerShell script that performs a Discord/Steam-style silent update:
/// 1. Waits for the exiting SpottyPlaylist PID to release `AppMutex` and file locks.
/// 2. Either runs the Inno Setup installer silently (`/VERYSILENT`, zero wizard UI) OR
///    atomically swaps a portable `.exe` in place (with rollback on error).
/// 3. Relaunches SpottyPlaylist automatically as the normal (non-elevated) user.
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

    let apply_block = if is_setup_installer {
        format!(
            r#"$logArg = '/LOG="' + {inno_log_q} + '"'
    $proc = Start-Process -FilePath {asset_q} -ArgumentList @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/SP-', '/CLOSEAPPLICATIONS', $logArg) -Wait -PassThru
    $code = $proc.ExitCode
    Add-Content -Path {update_log_q} -Value ("$(Get-Date -Format o) silent setup exit code: $code")
    if ($code -eq 0) {{
        Remove-Item -Path {asset_q} -Force -ErrorAction SilentlyContinue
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
    }}"#
        )
    } else {
        format!(
            r#"Remove-Item -Path {backup_q} -Force -ErrorAction SilentlyContinue
    Move-Item -Path {exe_q} -Destination {backup_q} -Force
    try {{
        Move-Item -Path {asset_q} -Destination {exe_q} -Force
        Remove-Item -Path {backup_q} -Force -ErrorAction SilentlyContinue
        Add-Content -Path {update_log_q} -Value ("$(Get-Date -Format o) portable exe swapped cleanly")
    }} catch {{
        if (Test-Path {backup_q}) {{
            Move-Item -Path {backup_q} -Destination {exe_q} -Force -ErrorAction SilentlyContinue
        }}
        throw
    }}"#
        )
    };

    format!(
        r#"$ErrorActionPreference = 'Stop'
$logDir = {log_dir_q}
New-Item -ItemType Directory -Path $logDir -Force | Out-Null
$relaunchExe = {exe_q}
Add-Content -Path {update_log_q} -Value ("$(Get-Date -Format o) updater started pid={current_pid} setup={is_setup_installer} asset=" + {asset_q})
$deadline = (Get-Date).AddSeconds(20)
while ((Get-Date) -lt $deadline) {{
    if (-not (Get-Process -Id {current_pid} -ErrorAction SilentlyContinue)) {{ break }}
    Start-Sleep -Milliseconds 200
}}
Start-Sleep -Milliseconds 300
try {{
    {apply_block}
}} catch {{
    Add-Content -Path {update_log_q} -Value ("$(Get-Date -Format o) update failed: $($_.Exception.Message)")
}} finally {{
    if (Test-Path $relaunchExe) {{
        Add-Content -Path {update_log_q} -Value ("$(Get-Date -Format o) relaunching " + $relaunchExe)
        Start-Process -FilePath $relaunchExe
    }} else {{
        Add-Content -Path {update_log_q} -Value ("$(Get-Date -Format o) relaunch target missing: " + $relaunchExe)
    }}
}}
"#
    )
}

/// Spawn the silent detached updater helper and relaunch SpottyPlaylist automatically once done.
/// No installer wizard window and no PowerShell console window are shown.
pub fn launch_silent_update_and_relaunch(
    asset_path: &Path,
    download_url: &str,
) -> Result<(), String> {
    if !asset_path.exists() {
        return Err("Downloaded update file does not exist".to_string());
    }
    let current_exe = std::env::current_exe()
        .map_err(|e| format!("Failed to locate current executable: {e}"))?;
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

    #[cfg(target_os = "windows")]
    {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;

        // NOTE: Do NOT combine CREATE_NO_WINDOW with DETACHED_PROCESS — Win32 documents them
        // as mutually exclusive and combining them can prevent PowerShell from executing.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let utf16_bytes: Vec<u8> = script
            .encode_utf16()
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        let encoded = STANDARD.encode(utf16_bytes);

        std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-EncodedCommand",
                &encoded,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Failed to start silent updater: {e}"))?;
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = script;
        Err("Silent self-update is only supported on Windows".to_string())
    }
}

/// Legacy helper kept for direct installer launch if needed.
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
