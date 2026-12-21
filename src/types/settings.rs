use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

use crate::error::DbError;

/// A string wrapper whose `Debug` implementation always redacts its value.
/// Prevents accidental credential leakage in structured `tracing` logs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Expose the inner secret strictly at the boundary that requires it (e.g. HTTP auth header).
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.trim().is_empty()
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            f.write_str("\"[EMPTY]\"")
        } else {
            f.write_str("\"[REDACTED]\"")
        }
    }
}

/// Host Spotify OAuth credentials (no member accounts ever used).
#[derive(Debug, Clone)]
pub struct SpotifyCredentials {
    pub client_id: String,
    pub client_secret: SecretString,
    pub refresh_token: SecretString,
    pub market: Option<String>,
}

impl SpotifyCredentials {
    pub fn is_complete(&self) -> bool {
        !self.client_id.trim().is_empty()
            && !self.client_secret.is_empty()
            && !self.refresh_token.is_empty()
    }
}

/// Discord bot configuration.
#[derive(Debug, Clone)]
pub struct DiscordCredentials {
    pub bot_token: SecretString,
    pub approver_user_ids: Vec<String>,
}

impl DiscordCredentials {
    pub fn is_complete(&self) -> bool {
        !self.bot_token.is_empty()
    }
}

/// Duplicate detection sensitivity presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SensitivityPreset {
    Strict,
    Balanced,
    Lenient,
}

impl SensitivityPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "STRICT",
            Self::Balanced => "BALANCED",
            Self::Lenient => "LENIENT",
        }
    }
}

impl FromStr for SensitivityPreset {
    type Err = DbError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "STRICT" => Ok(Self::Strict),
            "BALANCED" => Ok(Self::Balanced),
            "LENIENT" => Ok(Self::Lenient),
            other => Err(DbError::InvalidEnumValue {
                field: "dedup.sensitivity",
                value: other.to_string(),
            }),
        }
    }
}

/// Catch-up behavior when a channel has no `last_processed_message_id` yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BootstrapPolicy {
    StartFromNow,
    BackfillLastN,
}

impl BootstrapPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::StartFromNow => "START_FROM_NOW",
            Self::BackfillLastN => "BACKFILL_LAST_N",
        }
    }
}

impl FromStr for BootstrapPolicy {
    type Err = DbError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "START_FROM_NOW" => Ok(Self::StartFromNow),
            "BACKFILL_LAST_N" => Ok(Self::BackfillLastN),
            other => Err(DbError::InvalidEnumValue {
                field: "catchup.bootstrap_policy",
                value: other.to_string(),
            }),
        }
    }
}

/// Twitch chat command permission level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TwitchRolePolicy {
    #[default]
    Everyone,
    Subscribers,
    Vips,
    Moderators,
    Broadcaster,
}

impl TwitchRolePolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Everyone => "EVERYONE",
            Self::Subscribers => "SUBSCRIBERS",
            Self::Vips => "VIPS",
            Self::Moderators => "MODERATORS",
            Self::Broadcaster => "BROADCASTER",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Everyone => "Everyone",
            Self::Subscribers => "Subscribers+",
            Self::Vips => "VIPs+",
            Self::Moderators => "Moderators+",
            Self::Broadcaster => "Broadcaster only",
        }
    }
}

impl FromStr for TwitchRolePolicy {
    type Err = DbError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "EVERYONE" => Ok(Self::Everyone),
            "SUBSCRIBERS" => Ok(Self::Subscribers),
            "VIPS" => Ok(Self::Vips),
            "MODERATORS" => Ok(Self::Moderators),
            "BROADCASTER" => Ok(Self::Broadcaster),
            other => Err(DbError::InvalidEnumValue {
                field: "twitch.chat_role_policy",
                value: other.to_string(),
            }),
        }
    }
}

/// Target Spotify playlist pair used by Twitch multi-playlist routing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistTarget {
    pub playlist_id: String,
    pub playlist_name: String,
}

/// Twitch Channel Points custom reward returned by `GET /helix/channel_points/custom_rewards`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwitchCustomReward {
    pub id: String,
    pub title: String,
    pub cost: i64,
    pub is_user_input_required: bool,
    pub is_enabled: bool,
}

/// Maps one Twitch Channel Points reward (by ID or title) to one or more Spotify playlists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwitchRewardRule {
    pub enabled: bool,
    pub reward_filter: String,
    pub reward_title: String,
    pub playlists: Vec<PlaylistTarget>,
}

/// Maps one Twitch chat command prefix (e.g. `!rock`, `!chill`, `!sr`) to one or more Spotify playlists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwitchCommandRule {
    pub enabled: bool,
    pub command: String,
    pub role_policy: TwitchRolePolicy,
    pub playlists: Vec<PlaylistTarget>,
}

/// Host Twitch credentials (secrets DPAPI-protected; never sent to Spotify).
#[derive(Debug, Clone)]
pub struct TwitchCredentials {
    pub client_id: String,
    pub client_secret: SecretString,
    pub refresh_token: SecretString,
    pub broadcaster_id: String,
    pub channel_login: String,
}

impl TwitchCredentials {
    /// Complete when a client ID, refresh token, and channel login exist.
    /// `client_secret` is optional so public Device Code Flow logins work cleanly.
    pub fn is_complete(&self) -> bool {
        !self.client_id.trim().is_empty()
            && !self.refresh_token.is_empty()
            && !self.channel_login.trim().is_empty()
    }
}

/// UI color theme presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UiTheme {
    Dark,
    Light,
    HighContrast,
}

impl UiTheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "DARK",
            Self::Light => "LIGHT",
            Self::HighContrast => "HIGH_CONTRAST",
        }
    }
}

impl FromStr for UiTheme {
    type Err = DbError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "DARK" => Ok(Self::Dark),
            "LIGHT" => Ok(Self::Light),
            "HIGH_CONTRAST" => Ok(Self::HighContrast),
            other => Err(DbError::InvalidEnumValue {
                field: "ui.theme",
                value: other.to_string(),
            }),
        }
    }
}

/// Canonical SQLite `settings` keys shared across repositories and UI.
pub mod setting_keys {
    pub const SETUP_COMPLETED: &str = "setup_completed";
    pub const SPOTIFY_CLIENT_ID: &str = "spotify.client_id";
    pub const SPOTIFY_CLIENT_SECRET: &str = "spotify.client_secret";
    pub const SPOTIFY_REFRESH_TOKEN: &str = "spotify.refresh_token";
    pub const SPOTIFY_MARKET: &str = "spotify.market";
    pub const DISCORD_BOT_TOKEN: &str = "discord.bot_token";
    pub const DISCORD_APPROVER_USER_IDS: &str = "discord.approver_user_ids";
    pub const DISCORD_APPROVER_USERNAMES: &str = "discord.approver_usernames";
    pub const DISCORD_APPROVER_ROLE_IDS: &str = "discord.approver_role_ids";
    pub const DISCORD_ALLOW_SERVER_ADMINS: &str = "discord.allow_server_admins";
    pub const DISCORD_AUTO_DELETE_MESSAGE: &str = "discord.auto_delete_message";
    pub const DISCORD_REPLY_TO_SUBMISSIONS: &str = "discord.reply_to_submissions";
    pub const DISCORD_IGNORE_BOT_MESSAGES: &str = "discord.ignore_bot_messages";
    pub const DISCORD_ALLOW_MULTIPLE_LINKS: &str = "discord.allow_multiple_links_per_message";
    pub const DISCORD_APPROVER_ONLY_FEEDBACK: &str = "discord.approver_only_feedback";
    pub const DISCORD_RESOLVE_SHORT_LINKS: &str = "discord.resolve_short_links";
    pub const SECRETS_DPAPI_ENABLED: &str = "secrets.dpapi_enabled";

    // Twitch integration (Channel Points + Chat Commands)
    pub const TWITCH_ENABLED: &str = "twitch.enabled";
    pub const TWITCH_CLIENT_ID: &str = "twitch.client_id";
    pub const TWITCH_CLIENT_SECRET: &str = "twitch.client_secret";
    pub const TWITCH_REFRESH_TOKEN: &str = "twitch.refresh_token";
    pub const TWITCH_BROADCASTER_ID: &str = "twitch.broadcaster_id";
    pub const TWITCH_CHANNEL_LOGIN: &str = "twitch.channel_login";
    pub const TWITCH_TARGET_CHANNEL: &str = "twitch.target_channel";
    pub const TWITCH_BOT_CLIENT_ID: &str = "twitch.bot_client_id";
    pub const TWITCH_BOT_REFRESH_TOKEN: &str = "twitch.bot_refresh_token";
    pub const TWITCH_BOT_USER_ID: &str = "twitch.bot_user_id";
    pub const TWITCH_BOT_LOGIN: &str = "twitch.bot_login";
    pub const TWITCH_CHAT_ENABLED: &str = "twitch.chat_enabled";
    pub const TWITCH_CHAT_COMMAND: &str = "twitch.chat_command";
    pub const TWITCH_CHAT_ROLE_POLICY: &str = "twitch.chat_role_policy";
    pub const TWITCH_CHAT_PLAYLIST_ID: &str = "twitch.chat_playlist_id";
    pub const TWITCH_CHAT_PLAYLIST_NAME: &str = "twitch.chat_playlist_name";
    pub const TWITCH_CHAT_PLAYLISTS: &str = "twitch.chat_playlists";
    pub const TWITCH_COMMAND_RULES: &str = "twitch.command_rules";
    pub const TWITCH_REWARDS_ENABLED: &str = "twitch.rewards_enabled";
    pub const TWITCH_REWARD_FILTER: &str = "twitch.reward_filter";
    pub const TWITCH_REWARDS_PLAYLIST_ID: &str = "twitch.rewards_playlist_id";
    pub const TWITCH_REWARDS_PLAYLIST_NAME: &str = "twitch.rewards_playlist_name";
    pub const TWITCH_REWARDS_PLAYLISTS: &str = "twitch.rewards_playlists";
    pub const TWITCH_REWARD_RULES: &str = "twitch.reward_rules";
    pub const TWITCH_AUTO_UPDATE_REDEMPTION: &str = "twitch.auto_update_redemption";
    pub const TWITCH_REPLY_IN_CHAT: &str = "twitch.reply_in_chat";

    // In-app update notification & installer
    pub const UPDATER_MANIFEST_URL: &str = "updater.manifest_url";
    pub const UPDATER_CHECK_ON_STARTUP: &str = "updater.check_on_startup";
    pub const UPDATER_INCLUDE_BETA: &str = "updater.include_beta";
    pub const DEDUP_SENSITIVITY: &str = "dedup.sensitivity";
    pub const DEDUP_CHECK_LIVE_CACHE: &str = "dedup.check_live_playlist_cache";
    pub const DEDUP_FUZZY_THRESHOLD: &str = "dedup.title_artist_fuzzy_threshold";
    pub const CATCHUP_ENABLED_ON_STARTUP: &str = "catchup.enabled_on_startup";
    pub const CATCHUP_BOOTSTRAP_POLICY: &str = "catchup.bootstrap_policy";
    pub const CATCHUP_BOOTSTRAP_BACKFILL_LIMIT: &str = "catchup.bootstrap_backfill_limit";
    pub const APP_PAUSED: &str = "app.paused";
    pub const APP_CLOSE_TO_TRAY: &str = "app.close_to_tray";
    pub const UI_THEME: &str = "ui.theme";
    pub const UI_ZOOM_PERCENT: &str = "ui.zoom_percent";

    // Customizable Discord bot reply template keys
    pub const TEMPLATE_TRACK_ADDED: &str = "templates.track_added";
    pub const TEMPLATE_MULTI_PLAYLIST_SUMMARY: &str = "templates.multi_playlist_summary";
    pub const TEMPLATE_DUPLICATE_FLAGGED: &str = "templates.duplicate_flagged";
    pub const TEMPLATE_DUPLICATE_APPROVED: &str = "templates.duplicate_approved";
    pub const TEMPLATE_DUPLICATE_REJECTED: &str = "templates.duplicate_rejected";
    pub const TEMPLATE_NO_ROUTE_FALLBACK: &str = "templates.no_route_fallback";
    pub const TEMPLATE_SPOTIFY_ERROR: &str = "templates.spotify_error";
    pub const TEMPLATE_UNAUTHORIZED_BUTTON: &str = "templates.unauthorized_button";
}
