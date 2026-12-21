use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::{Client, Method, Response, StatusCode};
use serde::Serialize;
use tokio::time::sleep;
use tracing::{debug, warn};

use crate::error::SpotifyError;
use crate::spotify::auth::{RefreshTokenStore, SpotifyTokenManager};
use crate::spotify::models::{
    AddItemsRequest, AddItemsResponse, ApiPlaylist, ApiPlaylistItemEntry, ApiTrackOrEpisode,
    CreatePlaylistRequest, PagingObject, PlaylistSummary, SpotifyPlaylistItem, WebApiErrorWrapper,
};
use crate::types::{SpotifyCredentials, TrackMetadata};

/// Maximum number of Spotify URIs allowed per `POST /v1/playlists/{playlist_id}/items` call.
pub const MAX_ITEMS_BATCH_SIZE: usize = 100;

const MAX_RETRIES: u32 = 3;
const MAX_RETRY_AFTER_SECS: u64 = 60;
const USER_AGENT: &str = concat!("SpottyPlaylist/", env!("CARGO_PKG_VERSION"));

/// Configurable Spotify base URLs (defaults to production Spotify endpoints;
/// overridable for local mock HTTP tests).
#[derive(Debug, Clone)]
pub struct SpotifyEndpoints {
    pub accounts_base: String,
    pub api_base: String,
}

impl Default for SpotifyEndpoints {
    fn default() -> Self {
        Self {
            accounts_base: "https://accounts.spotify.com".to_string(),
            api_base: "https://api.spotify.com".to_string(),
        }
    }
}

impl SpotifyEndpoints {
    pub fn token_url(&self) -> String {
        format!("{}/api/token", self.accounts_base.trim_end_matches('/'))
    }

    pub fn api_url(&self, path: &str) -> String {
        format!(
            "{}/{}",
            self.api_base.trim_end_matches('/'),
            path.trim_start_matches('/')
        )
    }
}

/// Direct `reqwest` client for the Spotify Web API (2026 `/items` endpoints).
///
/// Privacy invariant: never accepts or transmits any Discord identifiers.
pub struct SpotifyClient {
    http: Client,
    endpoints: SpotifyEndpoints,
    token_mgr: SpotifyTokenManager,
    market: Option<String>,
}

impl SpotifyClient {
    pub fn new(
        credentials: SpotifyCredentials,
        endpoints: SpotifyEndpoints,
        refresh_store: Option<Arc<dyn RefreshTokenStore>>,
    ) -> Result<Self, SpotifyError> {
        let http = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(20))
            .build()?;

        let market = credentials.market.clone();
        let token_url = endpoints.token_url();
        let token_mgr = SpotifyTokenManager::new(http.clone(), token_url, credentials, refresh_store)?;

        Ok(Self {
            http,
            endpoints,
            token_mgr,
            market,
        })
    }

    /// Verify credentials silently by fetching the first page of playlists.
    /// Returns the total playlist count reported by Spotify.
    pub async fn test_connection(&self) -> Result<usize, SpotifyError> {
        let url = self.endpoints.api_url("/v1/me/playlists?limit=1&offset=0");
        let resp = self.send_with_retry(Method::GET, &url, Option::<&()>::None).await?;
        let page: PagingObject<ApiPlaylist> = resp.json().await?;
        Ok(page.total)
    }

    /// Fetch all playlists owned/followed by the host account via `GET /v1/me/playlists`.
    pub async fn list_my_playlists(&self) -> Result<Vec<PlaylistSummary>, SpotifyError> {
        let mut results = Vec::new();
        let mut offset = 0_usize;
        let limit = 50_usize;

        loop {
            let url = self
                .endpoints
                .api_url(&format!("/v1/me/playlists?limit={limit}&offset={offset}"));
            let resp = self.send_with_retry(Method::GET, &url, Option::<&()>::None).await?;
            let page: PagingObject<ApiPlaylist> = resp.json().await?;
            let count = page.items.len();
            results.extend(page.items.into_iter().map(PlaylistSummary::from));

            if page.next.is_none() || count < limit {
                break;
            }
            offset += count;
        }

        Ok(results)
    }

    /// Create a new empty playlist via `POST /v1/me/playlists`.
    pub async fn create_playlist(
        &self,
        name: &str,
        description: Option<&str>,
        public: bool,
    ) -> Result<PlaylistSummary, SpotifyError> {
        let url = self.endpoints.api_url("/v1/me/playlists");
        let body = CreatePlaylistRequest {
            name: name.trim().to_string(),
            description: description
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            public,
            collaborative: false,
        };
        let resp = self.send_with_retry(Method::POST, &url, Some(&body)).await?;
        let created: ApiPlaylist = resp.json().await?;
        Ok(PlaylistSummary::from(created))
    }

    /// Fetch track metadata via single-track `GET /v1/tracks/{track_id}`.
    /// Handles missing `external_ids.isrc` gracefully (`isrc: None`).
    pub async fn get_track(&self, track_id: &str) -> Result<TrackMetadata, SpotifyError> {
        let trimmed = track_id.trim();
        if trimmed.is_empty() {
            return Err(SpotifyError::InvalidTrackId("empty track ID".to_string()));
        }

        let path = match self.market.as_deref() {
            Some(mkt) if !mkt.is_empty() => format!("/v1/tracks/{trimmed}?market={mkt}"),
            _ => format!("/v1/tracks/{trimmed}"),
        };
        let url = self.endpoints.api_url(&path);
        let resp = self.send_with_retry(Method::GET, &url, Option::<&()>::None).await?;
        let api_track: ApiTrackOrEpisode = resp.json().await?;
        api_track
            .into_track_metadata()
            .ok_or_else(|| SpotifyError::InvalidTrackId(trimmed.to_string()))
    }

    /// Read all music track items in a playlist via `GET /v1/playlists/{playlist_id}/items`.
    /// Silently skips non-track entries (podcast episodes, local files without IDs).
    pub async fn list_playlist_items(
        &self,
        playlist_id: &str,
    ) -> Result<Vec<SpotifyPlaylistItem>, SpotifyError> {
        let mut results = Vec::new();
        let mut offset = 0_usize;
        let limit = 100_usize;

        loop {
            let mut path = format!("/v1/playlists/{playlist_id}/items?limit={limit}&offset={offset}");
            if let Some(mkt) = self.market.as_deref() {
                if !mkt.is_empty() {
                    path.push_str(&format!("&market={mkt}"));
                }
            }
            let url = self.endpoints.api_url(&path);
            let resp = self.send_with_retry(Method::GET, &url, Option::<&()>::None).await?;
            let page: PagingObject<ApiPlaylistItemEntry> = resp.json().await?;
            let fetched = page.items.len();

            for entry in page.items {
                if let Some(item) = entry.item {
                    if let Some(track) = item.into_track_metadata() {
                        results.push(SpotifyPlaylistItem {
                            added_at: entry.added_at,
                            track,
                        });
                    }
                }
            }

            if page.next.is_none() || fetched < limit {
                break;
            }
            offset += fetched;
        }

        Ok(results)
    }

    /// Add one or more track URIs to a playlist using the 2026 endpoint:
    /// `POST /v1/playlists/{playlist_id}/items`.
    ///
    /// Automatically chunks requests into batches of up to 100 URIs.
    /// Returns the list of `snapshot_id` values returned per batch (if present).
    pub async fn add_playlist_items(
        &self,
        playlist_id: &str,
        track_uris: &[String],
    ) -> Result<Vec<Option<String>>, SpotifyError> {
        if track_uris.is_empty() {
            return Ok(Vec::new());
        }

        let url = self
            .endpoints
            .api_url(&format!("/v1/playlists/{playlist_id}/items"));
        let mut snapshots = Vec::new();

        for chunk in track_uris.chunks(MAX_ITEMS_BATCH_SIZE) {
            let body = AddItemsRequest { uris: chunk };
            debug!(
                playlist_id = playlist_id,
                batch_len = chunk.len(),
                "adding items to Spotify playlist via /items"
            );
            let resp = self.send_with_retry(Method::POST, &url, Some(&body)).await?;
            let parsed: AddItemsResponse = resp.json().await?;
            snapshots.push(parsed.snapshot_id);
        }

        Ok(snapshots)
    }

    async fn send_with_retry<B: Serialize>(
        &self,
        method: Method,
        url: &str,
        body: Option<&B>,
    ) -> Result<Response, SpotifyError> {
        let mut token = self.token_mgr.get_access_token().await?;
        let mut refreshed_on_401 = false;
        let mut attempt = 0_u32;

        loop {
            let mut req = self.http.request(method.clone(), url).bearer_auth(&token);
            if let Some(payload) = body {
                req = req.json(payload);
            }

            let resp = match req.send().await {
                Ok(r) => r,
                Err(err) if (err.is_timeout() || err.is_connect()) && attempt < MAX_RETRIES => {
                    attempt += 1;
                    let delay = backoff_delay(attempt);
                    warn!(attempt, delay_ms = delay.as_millis() as u64, "transient Spotify HTTP error, retrying");
                    sleep(delay).await;
                    continue;
                }
                Err(err) => return Err(SpotifyError::Http(err)),
            };

            let status = resp.status();
            if status.is_success() {
                return Ok(resp);
            }

            // Single forced refresh on 401 Unauthorized.
            if status == StatusCode::UNAUTHORIZED && !refreshed_on_401 {
                refreshed_on_401 = true;
                token = self.token_mgr.force_refresh(&token).await?;
                continue;
            }

            // Honor HTTP 429 Retry-After header.
            if status == StatusCode::TOO_MANY_REQUESTS {
                let retry_after = parse_retry_after(&resp).unwrap_or(2);
                if attempt < MAX_RETRIES {
                    attempt += 1;
                    let capped = retry_after.min(MAX_RETRY_AFTER_SECS);
                    let delay = Duration::from_secs(capped) + Duration::from_millis(jitter_ms());
                    warn!(attempt, retry_after_secs = capped, "Spotify 429 rate limit, backing off");
                    sleep(delay).await;
                    continue;
                }
                return Err(SpotifyError::RateLimited {
                    retry_after_secs: retry_after,
                });
            }

            // Bounded exponential backoff on 5xx responses.
            if status.is_server_error() && attempt < MAX_RETRIES {
                attempt += 1;
                let delay = backoff_delay(attempt);
                warn!(attempt, status = status.as_u16(), "Spotify 5xx error, retrying");
                sleep(delay).await;
                continue;
            }

            let text = resp.text().await.unwrap_or_default();
            let message = serde_json::from_str::<WebApiErrorWrapper>(&text)
                .map(|w| w.error.message)
                .unwrap_or_else(|_| {
                    if text.is_empty() {
                        format!("HTTP {}", status.as_u16())
                    } else {
                        text.chars().take(240).collect()
                    }
                });

            return Err(SpotifyError::Api {
                status: status.as_u16(),
                message,
            });
        }
    }
}

fn parse_retry_after(resp: &Response) -> Option<u64> {
    resp.headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
}

fn backoff_delay(attempt: u32) -> Duration {
    let base_ms: u64 = match attempt {
        1 => 500,
        2 => 1500,
        _ => 4500,
    };
    Duration::from_millis(base_ms + jitter_ms())
}

fn jitter_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| (d.subsec_nanos() % 250) as u64)
        .unwrap_or(0)
}
