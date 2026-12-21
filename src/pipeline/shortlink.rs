use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use reqwest::{redirect::Policy, Client, Url};
use thiserror::Error;

/// Strict maximum number of redirect hops allowed when expanding a `spotify.link` URL.
pub const MAX_REDIRECT_HOPS: usize = 3;

/// Per-request timeout when resolving a short link.
pub const SHORTLINK_TIMEOUT: Duration = Duration::from_secs(4);

/// Official short-link host strictly allowlisted by default.
pub const ALLOWED_SHORTLINK_HOST: &str = "spotify.link";

/// Canonical destination host for extracted tracks.
pub const CANONICAL_TRACK_HOST: &str = "open.spotify.com";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ShortLinkError {
    #[error("invalid URL: {0}")]
    InvalidUrl(String),

    #[error("disallowed host '{0}' (only spotify.link -> open.spotify.com is permitted)")]
    DisallowedHost(String),

    #[error("disallowed URL scheme '{0}'")]
    DisallowedScheme(String),

    #[error("short link exceeded maximum redirect hops ({MAX_REDIRECT_HOPS})")]
    TooManyRedirects,

    #[error("short link did not redirect to a Spotify track URL")]
    NotATrackUrl,

    #[error("short link request failed: {0}")]
    Http(String),
}

fn shortlink_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)https?://spotify\.link/[A-Za-z0-9_-]+")
            .expect("compiled spotify.link regex must be valid")
    })
}

fn track_path_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^/(?:intl-[a-z]{2,5}/)?track/([A-Za-z0-9]{22})(?:/)?$")
            .expect("compiled track path regex must be valid")
    })
}

/// Extract unique `spotify.link/...` URLs from Discord message text (capped at 10).
pub fn extract_short_links(content: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for m in shortlink_regex().find_iter(content) {
        let raw = m.as_str().trim_end_matches(['.', ',', ';', ')', '>', ']']);
        if seen.insert(raw.to_lowercase()) {
            out.push(raw.to_string());
        }
        if out.len() >= crate::pipeline::MAX_LINKS_PER_MESSAGE {
            break;
        }
    }
    out
}

/// Extract a canonical `https://open.spotify.com/track/{id}` URL if `url` points to a Spotify track.
pub fn extract_canonical_track_url(url: &Url) -> Option<String> {
    if !matches!(url.scheme(), "https" | "http") {
        return None;
    }
    let host = url.host_str()?;
    if !host.eq_ignore_ascii_case(CANONICAL_TRACK_HOST) {
        return None;
    }
    let caps = track_path_regex().captures(url.path())?;
    let track_id = caps.get(1)?.as_str();
    Some(format!("https://open.spotify.com/track/{track_id}"))
}

/// Build an HTTP client that **never** follows redirects automatically.
pub fn build_shortlink_client(timeout: Duration) -> Result<Client, ShortLinkError> {
    Client::builder()
        .redirect(Policy::none())
        .timeout(timeout)
        .user_agent(concat!("SpottyPlaylist/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| ShortLinkError::Http(e.to_string()))
}

/// Resolve a `spotify.link/...` URL strictly to a canonical `https://open.spotify.com/track/{id}` URL.
///
/// Never follows redirects to arbitrary external hosts.
pub async fn resolve_short_link(raw_url: &str) -> Result<String, ShortLinkError> {
    let client = build_shortlink_client(SHORTLINK_TIMEOUT)?;
    resolve_short_link_with_allowlist(
        &client,
        raw_url,
        &[ALLOWED_SHORTLINK_HOST],
        MAX_REDIRECT_HOPS,
        false,
    )
    .await
}

/// Testable core resolver with explicit host allowlist and hop cap.
///
/// When `allow_loopback_target` is `false` (production default), only
/// `https://open.spotify.com/track/{id}` (or `http://`) is accepted as the final track target.
pub async fn resolve_short_link_with_allowlist(
    client: &Client,
    raw_url: &str,
    allowed_redirect_hosts: &[&str],
    max_hops: usize,
    allow_loopback_target: bool,
) -> Result<String, ShortLinkError> {
    let mut current = Url::parse(raw_url.trim())
        .map_err(|e| ShortLinkError::InvalidUrl(e.to_string()))?;

    validate_redirect_url(&current, allowed_redirect_hosts)?;

    for _hop in 0..max_hops {
        let resp = client
            .get(current.clone())
            .send()
            .await
            .map_err(|e| ShortLinkError::Http(e.to_string()))?;

        if !resp.status().is_redirection() {
            // Allow final page only if the current URL itself is already a canonical track URL.
            if let Some(track_url) = extract_canonical_track_url(&current) {
                return Ok(track_url);
            }
            return Err(ShortLinkError::NotATrackUrl);
        }

        let Some(location_hdr) = resp.headers().get(reqwest::header::LOCATION) else {
            return Err(ShortLinkError::NotATrackUrl);
        };
        let location_str = location_hdr
            .to_str()
            .map_err(|_| ShortLinkError::InvalidUrl("non-UTF8 Location header".to_string()))?;

        let next = current
            .join(location_str.trim())
            .map_err(|e| ShortLinkError::InvalidUrl(e.to_string()))?;

        if !matches!(next.scheme(), "https" | "http") {
            return Err(ShortLinkError::DisallowedScheme(next.scheme().to_string()));
        }

        // Check if redirect reached the canonical Spotify track URL.
        if let Some(canonical) = extract_canonical_track_url(&next) {
            return Ok(canonical);
        }

        // Test-only option so loopback mocks can simulate multi-hop redirect chains.
        if allow_loopback_target && is_loopback_host(&next) {
            if let Some(caps) = track_path_regex().captures(next.path()) {
                let id = caps.get(1).map(|m| m.as_str()).unwrap_or_default();
                if !id.is_empty() {
                    return Ok(format!("https://open.spotify.com/track/{id}"));
                }
            }
        }

        // Reject any external domain outside the strict allowlist immediately.
        validate_redirect_url(&next, allowed_redirect_hosts)?;
        current = next;
    }

    Err(ShortLinkError::TooManyRedirects)
}

fn validate_redirect_url(url: &Url, allowed_hosts: &[&str]) -> Result<(), ShortLinkError> {
    if !matches!(url.scheme(), "https" | "http") {
        return Err(ShortLinkError::DisallowedScheme(url.scheme().to_string()));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(ShortLinkError::DisallowedHost("userinfo not permitted".to_string()));
    }
    let host = url
        .host_str()
        .ok_or_else(|| ShortLinkError::InvalidUrl("missing host".to_string()))?;
    if allowed_hosts.iter().any(|h| h.eq_ignore_ascii_case(host)) {
        return Ok(());
    }
    Err(ShortLinkError::DisallowedHost(host.to_string()))
}

fn is_loopback_host(url: &Url) -> bool {
    matches!(url.host_str(), Some("127.0.0.1" | "localhost"))
}
