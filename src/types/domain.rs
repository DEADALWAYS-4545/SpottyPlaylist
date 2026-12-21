use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

use crate::error::DbError;

/// Routing mode for a Discord channel rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RoutingMode {
    OneToOne,
    Broadcast,
    Prefix,
}

impl RoutingMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OneToOne => "ONE_TO_ONE",
            Self::Broadcast => "BROADCAST",
            Self::Prefix => "PREFIX",
        }
    }
}

impl fmt::Display for RoutingMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for RoutingMode {
    type Err = DbError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "ONE_TO_ONE" => Ok(Self::OneToOne),
            "BROADCAST" => Ok(Self::Broadcast),
            "PREFIX" => Ok(Self::Prefix),
            other => Err(DbError::InvalidEnumValue {
                field: "rule_mode",
                value: other.to_string(),
            }),
        }
    }
}

/// Core submission lifecycle status stored in `track_history.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SubmissionStatus {
    Added,
    PendingApproval,
    Rejected,
}

impl SubmissionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Added => "ADDED",
            Self::PendingApproval => "PENDING_APPROVAL",
            Self::Rejected => "REJECTED",
        }
    }
}

impl fmt::Display for SubmissionStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SubmissionStatus {
    type Err = DbError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "ADDED" => Ok(Self::Added),
            "PENDING_APPROVAL" => Ok(Self::PendingApproval),
            "REJECTED" => Ok(Self::Rejected),
            other => Err(DbError::InvalidEnumValue {
                field: "status",
                value: other.to_string(),
            }),
        }
    }
}

/// Remote Spotify delivery state stored in `track_history.spotify_add_state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SpotifyAddState {
    NotAttempted,
    Queued,
    Synced,
    Failed,
}

impl SpotifyAddState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotAttempted => "NOT_ATTEMPTED",
            Self::Queued => "QUEUED",
            Self::Synced => "SYNCED",
            Self::Failed => "FAILED",
        }
    }
}

impl fmt::Display for SpotifyAddState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SpotifyAddState {
    type Err = DbError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "NOT_ATTEMPTED" => Ok(Self::NotAttempted),
            "QUEUED" => Ok(Self::Queued),
            "SYNCED" => Ok(Self::Synced),
            "FAILED" => Ok(Self::Failed),
            other => Err(DbError::InvalidEnumValue {
                field: "spotify_add_state",
                value: other.to_string(),
            }),
        }
    }
}

/// Origin platform for a submission (stored locally only — never sent to Spotify).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SubmitterPlatform {
    #[default]
    Discord,
    TwitchChat,
    TwitchChannelPoints,
}

impl SubmitterPlatform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Discord => "DISCORD",
            Self::TwitchChat => "TWITCH_CHAT",
            Self::TwitchChannelPoints => "TWITCH_CHANNEL_POINTS",
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::Discord => "DC",
            Self::TwitchChat => "TW",
            Self::TwitchChannelPoints => "PTS",
        }
    }
}

impl fmt::Display for SubmitterPlatform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SubmitterPlatform {
    type Err = DbError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "DISCORD" | "" => Ok(Self::Discord),
            "TWITCH_CHAT" => Ok(Self::TwitchChat),
            "TWITCH_CHANNEL_POINTS" => Ok(Self::TwitchChannelPoints),
            other => Err(DbError::InvalidEnumValue {
                field: "submitter_platform",
                value: other.to_string(),
            }),
        }
    }
}

/// Source pipeline trigger stored in `track_history.source`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SubmissionSource {
    Live,
    Catchup,
}

impl SubmissionSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Live => "LIVE",
            Self::Catchup => "CATCHUP",
        }
    }
}

impl fmt::Display for SubmissionSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SubmissionSource {
    type Err = DbError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "LIVE" => Ok(Self::Live),
            "CATCHUP" => Ok(Self::Catchup),
            other => Err(DbError::InvalidEnumValue {
                field: "source",
                value: other.to_string(),
            }),
        }
    }
}

/// Duplicate match tier stored in `approval_queue.duplicate_reason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DuplicateReason {
    ExactTrackId,
    IsrcMatch,
    TitleArtistMatch,
}

impl DuplicateReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExactTrackId => "EXACT_TRACK_ID",
            Self::IsrcMatch => "ISRC_MATCH",
            Self::TitleArtistMatch => "TITLE_ARTIST_MATCH",
        }
    }

    pub fn human_label(self) -> &'static str {
        match self {
            Self::ExactTrackId => "Exact track ID",
            Self::IsrcMatch => "ISRC match",
            Self::TitleArtistMatch => "Title + Artist match",
        }
    }
}

impl fmt::Display for DuplicateReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DuplicateReason {
    type Err = DbError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "EXACT_TRACK_ID" => Ok(Self::ExactTrackId),
            "ISRC_MATCH" => Ok(Self::IsrcMatch),
            "TITLE_ARTIST_MATCH" => Ok(Self::TitleArtistMatch),
            other => Err(DbError::InvalidEnumValue {
                field: "duplicate_reason",
                value: other.to_string(),
            }),
        }
    }
}

/// State of an item in `approval_queue`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QueueState {
    Pending,
    Approved,
    Rejected,
}

impl QueueState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
        }
    }
}

impl FromStr for QueueState {
    type Err = DbError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "PENDING" => Ok(Self::Pending),
            "APPROVED" => Ok(Self::Approved),
            "REJECTED" => Ok(Self::Rejected),
            other => Err(DbError::InvalidEnumValue {
                field: "queue_state",
                value: other.to_string(),
            }),
        }
    }
}

/// Who resolved an approval queue entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ResolvedByType {
    LocalUi,
    DiscordButton,
}

impl ResolvedByType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LocalUi => "LOCAL_UI",
            Self::DiscordButton => "DISCORD_BUTTON",
        }
    }
}

impl FromStr for ResolvedByType {
    type Err = DbError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "LOCAL_UI" => Ok(Self::LocalUi),
            "DISCORD_BUTTON" => Ok(Self::DiscordButton),
            other => Err(DbError::InvalidEnumValue {
                field: "resolved_by_type",
                value: other.to_string(),
            }),
        }
    }
}

/// Persisted routing rule row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingRule {
    pub id: i64,
    pub discord_guild_id: Option<String>,
    pub discord_channel_id: String,
    pub discord_channel_name: String,
    pub rule_mode: RoutingMode,
    pub prefix: Option<String>,
    pub is_fallback: bool,
    pub target_playlist_id: String,
    pub target_playlist_name: String,
    pub priority: i64,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
}

/// Data required to create or update a routing rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewRoutingRule {
    pub discord_guild_id: Option<String>,
    pub discord_channel_id: String,
    pub discord_channel_name: String,
    pub rule_mode: RoutingMode,
    pub prefix: Option<String>,
    pub is_fallback: bool,
    pub target_playlist_id: String,
    pub target_playlist_name: String,
    pub priority: i64,
    pub enabled: bool,
}

/// Per-channel downtime catch-up state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelSyncState {
    pub discord_channel_id: String,
    pub discord_guild_id: Option<String>,
    pub discord_channel_name: String,
    pub last_processed_message_id: Option<String>,
    pub last_catchup_at: Option<String>,
    pub last_live_message_at: Option<String>,
    pub last_error: Option<String>,
    pub updated_at: String,
}

/// Canonical Spotify track metadata (contains zero Discord identifiers).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackMetadata {
    pub track_id: String,
    pub track_uri: String,
    pub isrc: Option<String>,
    pub title: String,
    pub primary_artist: String,
    pub all_artists: Vec<String>,
    pub album_name: String,
    pub duration_ms: u64,
}

/// Persisted `track_history` record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackHistoryEntry {
    pub id: i64,
    pub discord_message_id: String,
    pub discord_channel_id: String,
    pub discord_guild_id: Option<String>,
    /// Local audit/moderation only — never sent to Spotify.
    pub discord_user_id: String,
    pub submitter_platform: SubmitterPlatform,
    pub submitter_name: String,
    pub approved_by_name: Option<String>,
    pub raw_url: String,
    pub track_id: String,
    pub track_uri: String,
    pub isrc: Option<String>,
    pub title: String,
    pub primary_artist: String,
    pub all_artists: Vec<String>,
    pub normalized_title_artist: String,
    pub album_name: String,
    pub duration_ms: i64,
    pub target_playlist_id: String,
    pub target_playlist_name: String,
    pub matched_rule_id: Option<i64>,
    pub matched_prefix: Option<String>,
    pub status: SubmissionStatus,
    pub spotify_add_state: SpotifyAddState,
    pub source: SubmissionSource,
    pub last_error: Option<String>,
    pub submitted_at: String,
    pub resolved_at: Option<String>,
}

/// Input payload for inserting a new submission into `track_history`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTrackHistory {
    pub discord_message_id: String,
    pub discord_channel_id: String,
    pub discord_guild_id: Option<String>,
    pub discord_user_id: String,
    pub submitter_platform: SubmitterPlatform,
    pub submitter_name: String,
    pub approved_by_name: Option<String>,
    pub raw_url: String,
    pub track_id: String,
    pub track_uri: String,
    pub isrc: Option<String>,
    pub title: String,
    pub primary_artist: String,
    pub all_artists: Vec<String>,
    pub normalized_title_artist: String,
    pub album_name: String,
    pub duration_ms: i64,
    pub target_playlist_id: String,
    pub target_playlist_name: String,
    pub matched_rule_id: Option<i64>,
    pub matched_prefix: Option<String>,
    pub status: SubmissionStatus,
    pub spotify_add_state: SpotifyAddState,
    pub source: SubmissionSource,
    pub last_error: Option<String>,
    pub submitted_at: String,
    pub resolved_at: Option<String>,
}

/// Joined view of an approval queue entry and its underlying submission.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingApprovalView {
    pub approval_id: i64,
    pub history_id: i64,
    pub target_playlist_id: String,
    pub target_playlist_name: String,
    pub duplicate_reason: DuplicateReason,
    pub matched_history_id: Option<i64>,
    pub matched_track_id: String,
    pub matched_isrc: Option<String>,
    pub matched_title: String,
    pub matched_artist: String,
    pub similarity_score: Option<f64>,
    pub discord_prompt_channel_id: Option<String>,
    pub discord_prompt_message_id: Option<String>,
    pub queue_state: QueueState,
    pub created_at: String,
    pub submitted_track_id: String,
    pub submitted_track_uri: String,
    pub submitted_isrc: Option<String>,
    pub submitted_title: String,
    pub submitted_primary_artist: String,
    pub submitted_album_name: String,
    pub submitted_duration_ms: i64,
    pub source: SubmissionSource,
    pub discord_channel_id: String,
    pub submitter_platform: SubmitterPlatform,
    pub submitter_name: String,
    pub submitted_at: String,
}

/// Lightweight cached Spotify playlist summary (`GET /v1/me/playlists`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedPlaylist {
    pub playlist_id: String,
    pub name: String,
    pub description: String,
    pub is_public: bool,
    pub item_count: i64,
    pub snapshot_id: Option<String>,
    pub last_synced_at: String,
}

/// Lightweight cached Spotify playlist item (`GET /v1/playlists/{id}/items`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedPlaylistItem {
    pub playlist_id: String,
    pub track_id: String,
    pub isrc: Option<String>,
    pub title: String,
    pub primary_artist: String,
    pub normalized_title_artist: String,
    pub added_at: Option<String>,
    pub synced_at: String,
}
