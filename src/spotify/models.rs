use serde::{Deserialize, Serialize};

use crate::types::TrackMetadata;

/// Response from `POST https://accounts.spotify.com/api/token`.
#[derive(Debug, Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub token_type: String,
    #[serde(default = "default_expires_in")]
    pub expires_in: u64,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
}

fn default_expires_in() -> u64 {
    3600
}

/// Error body returned by Spotify OAuth or Web API endpoints.
#[derive(Debug, Deserialize)]
pub struct OAuthErrorResponse {
    pub error: String,
    #[serde(default)]
    pub error_description: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct WebApiErrorWrapper {
    pub error: WebApiErrorBody,
}

#[derive(Debug, Deserialize)]
pub struct WebApiErrorBody {
    pub status: Option<u16>,
    pub message: String,
}

/// Generic Spotify paging object.
#[derive(Debug, Deserialize)]
pub struct PagingObject<T> {
    pub items: Vec<T>,
    #[serde(default)]
    pub next: Option<String>,
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub limit: usize,
    #[serde(default)]
    pub offset: usize,
}

/// Simplified playlist entry from `GET /v1/me/playlists` or `POST /v1/me/playlists`.
#[derive(Debug, Clone, Deserialize)]
pub struct ApiPlaylist {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub public: Option<bool>,
    #[serde(default)]
    pub snapshot_id: Option<String>,
    /// 2026 `/items` responses may expose `items.total`; older shapes use `tracks.total`.
    #[serde(default, alias = "tracks")]
    pub items: Option<ApiPlaylistCount>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ApiPlaylistCount {
    #[serde(default)]
    pub total: usize,
}

/// Clean domain summary of a host Spotify playlist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistSummary {
    pub playlist_id: String,
    pub name: String,
    pub description: String,
    pub is_public: bool,
    pub item_count: usize,
    pub snapshot_id: Option<String>,
}

impl From<ApiPlaylist> for PlaylistSummary {
    fn from(p: ApiPlaylist) -> Self {
        Self {
            playlist_id: p.id,
            name: p.name,
            description: p.description.unwrap_or_default(),
            is_public: p.public.unwrap_or(false),
            item_count: p.items.map(|c| c.total).unwrap_or(0),
            snapshot_id: p.snapshot_id,
        }
    }
}

/// Request body for `POST /v1/me/playlists` (empty playlist creation; no `uris` field).
#[derive(Debug, Clone, Serialize)]
pub struct CreatePlaylistRequest {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub public: bool,
    pub collaborative: bool,
}

/// Request body for `POST /v1/playlists/{playlist_id}/items` (max 100 URIs).
#[derive(Debug, Clone, Serialize)]
pub struct AddItemsRequest<'a> {
    pub uris: &'a [String],
}

/// Response from `POST /v1/playlists/{playlist_id}/items`.
#[derive(Debug, Clone, Deserialize)]
pub struct AddItemsResponse {
    #[serde(default)]
    pub snapshot_id: Option<String>,
}

/// Wrapper item inside `GET /v1/playlists/{playlist_id}/items`.
/// Uses `#[serde(alias = "track")]` to accept both `item` and `track` payload shapes cleanly.
#[derive(Debug, Clone, Deserialize)]
pub struct ApiPlaylistItemEntry {
    #[serde(default)]
    pub added_at: Option<String>,
    #[serde(default, alias = "track")]
    pub item: Option<ApiTrackOrEpisode>,
}

/// Track object inside `GET /v1/tracks/{id}` or `GET /v1/playlists/{id}/items`.
#[derive(Debug, Clone, Deserialize)]
pub struct ApiTrackOrEpisode {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub uri: Option<String>,
    #[serde(default, rename = "type")]
    pub item_type: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub artists: Vec<ApiArtist>,
    #[serde(default)]
    pub album: Option<ApiAlbum>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub external_ids: Option<ApiExternalIds>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ApiArtist {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ApiAlbum {
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ApiExternalIds {
    #[serde(default)]
    pub isrc: Option<String>,
}

/// Domain representation of a music track returned from a playlist's `/items` listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpotifyPlaylistItem {
    pub added_at: Option<String>,
    pub track: TrackMetadata,
}

impl ApiTrackOrEpisode {
    /// Convert into [`TrackMetadata`] if this item represents a music track with a valid ID.
    /// Episodes, local files without IDs, and unavailable items return `None`.
    pub fn into_track_metadata(self) -> Option<TrackMetadata> {
        if let Some(kind) = self.item_type.as_deref() {
            if kind != "track" {
                return None;
            }
        }
        let track_id = self.id.filter(|s| !s.trim().is_empty())?;
        let track_uri = self
            .uri
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("spotify:track:{track_id}"));
        let all_artists: Vec<String> = self.artists.into_iter().map(|a| a.name).collect();
        let primary_artist = all_artists
            .first()
            .cloned()
            .unwrap_or_else(|| "Unknown Artist".to_string());
        let isrc = self
            .external_ids
            .and_then(|e| e.isrc)
            .map(|s| s.trim().to_uppercase())
            .filter(|s| !s.is_empty());

        Some(TrackMetadata {
            track_id,
            track_uri,
            isrc,
            title: self.name,
            primary_artist,
            all_artists,
            album_name: self.album.map(|a| a.name).unwrap_or_default(),
            duration_ms: self.duration_ms,
        })
    }
}
