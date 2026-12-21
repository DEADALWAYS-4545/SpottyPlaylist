use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::types::AvailableUpdate;

const CHECK_TIMEOUT_SECS: u64 = 12;
const DOWNLOAD_TIMEOUT_SECS: u64 = 120;

/// Built-in GitHub Releases API endpoint for automatic SpottyPlaylist updates.
pub const DEFAULT_UPDATER_MANIFEST_URL: &str =
    "https://api.github.com/repos/DEADALWAYS-4545/SpottyPlaylist/releases/latest";

/// Return the custom update manifest URL if supplied, otherwise the built-in GitHub repo URL.
pub fn resolve_manifest_url(custom: &str) -> String {
    let trimmed = custom.trim();
    if trimmed.is_empty() {
        DEFAULT_UPDATER_MANIFEST_URL.to_string()
    } else {
        trimmed.to_string()
    }
}

/// Compare two version strings (`major.minor.patch`, optional leading `v`/`V`).
/// Returns `true` if `candidate` is strictly newer than `current`.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

/// Parse either a simple SpottyPlaylist JSON manifest OR a GitHub Releases API response.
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

    // Format 2: GitHub Releases API JSON (`tag_name`, `body`, `assets[]`)
    if value.get("tag_name").is_some() {
        let gh: GitHubRelease = serde_json::from_value(value)
            .map_err(|e| format!("Invalid GitHub release JSON: {e}"))?;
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

        // Support optional SHA-256 hint inside release notes (`SHA256: <64-hex>`).
        let sha256 = gh
            .body
            .as_deref()
            .and_then(extract_sha256_from_notes);

        return Ok(AvailableUpdate {
            version,
            notes: gh.body.unwrap_or_default(),
            download_url: asset.browser_download_url.clone(),
            sha256,
            published_at: gh.published_at,
        });
    }

    Err("Unrecognized update manifest format (expected custom JSON or GitHub Releases API)".to_string())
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
    let trimmed = manifest_url.trim();
    if trimmed.is_empty() {
        return Err("Update manifest URL is not configured".to_string());
    }
    if !trimmed.starts_with("https://") {
        return Err("Update manifest URL must use https://".to_string());
    }

    let client = Client::builder()
        .timeout(Duration::from_secs(CHECK_TIMEOUT_SECS))
        .user_agent(concat!("SpottyPlaylist/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("Failed to build update HTTP client: {e}"))?;

    let resp = client
        .get(trimmed)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("Update check request failed: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Update server returned HTTP {}", resp.status()));
    }

    let body = resp
        .text()
        .await
        .map_err(|e| format!("Failed to read update manifest: {e}"))?;
    let update = parse_update_manifest(&body)?;

    if is_newer_version(current_version, &update.version) {
        Ok(Some(update))
    } else {
        Ok(None)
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

/// Launch the downloaded installer detached so SpottyPlaylist can exit and release `AppMutex`.
pub fn launch_installer(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err("Downloaded update installer does not exist".to_string());
    }
    std::process::Command::new(path)
        .spawn()
        .map_err(|e| format!("Failed to launch update installer: {e}"))?;
    Ok(())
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
