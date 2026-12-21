use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::types::{
    BootstrapPolicy, CachedPlaylist, ChannelSyncState, NewRoutingRule, PendingApprovalView,
    PlaylistTarget, RoutingRule, SensitivityPreset, SubmissionSource, SubmissionStatus,
    TrackHistoryEntry, TwitchCommandRule, TwitchCustomReward, TwitchRewardRule, TwitchRolePolicy,
    UiTheme,
};

/// Connection status reported for Twitch EventSub/IRC.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TwitchConnectionState {
    #[default]
    Disabled,
    NotConfigured,
    Connecting,
    Connected { channel_login: String },
    AuthError(String),
    Disconnected,
}

/// Metadata describing a newer app release fetched from the configured manifest URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvailableUpdate {
    pub version: String,
    pub notes: String,
    pub download_url: String,
    pub sha256: Option<String>,
    pub published_at: Option<String>,
}

/// Connection status reported for Discord gateway/REST.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiscordConnectionState {
    NotConfigured,
    Connecting,
    Connected { bot_username: String },
    Reconnecting,
    AuthError(String),
    Disconnected,
}

/// Connection status reported for Spotify silent token auth.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpotifyConnectionState {
    NotConfigured,
    Refreshing,
    Ready,
    AuthExpired(String),
    Error(String),
}

/// Lightweight snapshot broadcast from worker to UI via `tokio::sync::watch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusSnapshot {
    pub discord: DiscordConnectionState,
    pub spotify: SpotifyConnectionState,
    pub twitch: TwitchConnectionState,
    pub paused: bool,
    pub pending_approvals: u64,
    pub active_catchup_channel: Option<String>,
    pub available_update: Option<AvailableUpdate>,
    pub last_error: Option<String>,
}

impl Default for StatusSnapshot {
    fn default() -> Self {
        Self {
            discord: DiscordConnectionState::NotConfigured,
            spotify: SpotifyConnectionState::NotConfigured,
            twitch: TwitchConnectionState::Disabled,
            paused: false,
            pending_approvals: 0,
            active_catchup_channel: None,
            available_update: None,
            last_error: None,
        }
    }
}

/// Search and filter parameters for `track_history` queries and exports.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryFilterDto {
    pub search: String,
    pub status: Option<SubmissionStatus>,
    pub source: Option<SubmissionSource>,
    pub target_playlist_id: Option<String>,
    pub discord_channel_id: Option<String>,
}

/// Full editable configuration payload exchanged between the Settings/Setup UI and the worker.
#[derive(Debug, Clone)]
pub struct FullSettingsDraft {
    pub setup_completed: bool,
    pub spotify_client_id: String,
    pub spotify_client_secret: String,
    pub spotify_refresh_token: String,
    pub spotify_market: String,
    pub discord_bot_token: String,
    pub approver_user_ids: Vec<String>,
    pub approver_usernames: Vec<String>,
    pub approver_role_ids: Vec<String>,
    pub discord_allow_server_admins: bool,
    pub discord_auto_delete_message: bool,
    pub discord_reply_to_submissions: bool,
    pub discord_ignore_bot_messages: bool,
    pub discord_allow_multiple_links: bool,
    pub discord_approver_only_feedback: bool,
    pub discord_resolve_short_links: bool,
    pub secrets_dpapi_enabled: bool,
    // Twitch settings
    pub twitch_enabled: bool,
    pub twitch_client_id: String,
    pub twitch_client_secret: String,
    pub twitch_refresh_token: String,
    pub twitch_broadcaster_id: String,
    pub twitch_channel_login: String,
    pub twitch_target_channel: String,
    pub twitch_bot_client_id: String,
    pub twitch_bot_refresh_token: String,
    pub twitch_bot_user_id: String,
    pub twitch_bot_login: String,
    pub twitch_chat_enabled: bool,
    pub twitch_chat_command: String,
    pub twitch_chat_role_policy: TwitchRolePolicy,
    pub twitch_chat_playlist_id: String,
    pub twitch_chat_playlist_name: String,
    pub twitch_chat_playlists: Vec<PlaylistTarget>,
    pub twitch_command_rules: Vec<TwitchCommandRule>,
    pub twitch_rewards_enabled: bool,
    pub twitch_reward_filter: String,
    pub twitch_rewards_playlist_id: String,
    pub twitch_rewards_playlist_name: String,
    pub twitch_rewards_playlists: Vec<PlaylistTarget>,
    pub twitch_reward_rules: Vec<TwitchRewardRule>,
    pub twitch_auto_update_redemption: bool,
    pub twitch_reply_in_chat: bool,
    // Updater settings
    pub updater_manifest_url: String,
    pub updater_check_on_startup: bool,
    pub updater_include_beta: bool,
    pub dedup_sensitivity: SensitivityPreset,
    pub dedup_check_live_cache: bool,
    pub dedup_fuzzy_threshold: f64,
    pub catchup_enabled_on_startup: bool,
    pub catchup_bootstrap_policy: BootstrapPolicy,
    pub catchup_bootstrap_backfill_limit: u64,
    pub app_paused: bool,
    pub app_close_to_tray: bool,
    pub ui_theme: UiTheme,
    pub ui_zoom_percent: u32,
    pub template_track_added: String,
    pub template_multi_playlist_summary: String,
    pub template_duplicate_flagged: String,
    pub template_duplicate_approved: String,
    pub template_duplicate_rejected: String,
    pub template_no_route_fallback: String,
    pub template_spotify_error: String,
    pub template_unauthorized_button: String,
}

impl Default for FullSettingsDraft {
    fn default() -> Self {
        Self {
            setup_completed: false,
            spotify_client_id: String::new(),
            spotify_client_secret: String::new(),
            spotify_refresh_token: String::new(),
            spotify_market: String::new(),
            discord_bot_token: String::new(),
            approver_user_ids: Vec::new(),
            approver_usernames: Vec::new(),
            approver_role_ids: Vec::new(),
            discord_allow_server_admins: true,
            discord_auto_delete_message: false,
            discord_reply_to_submissions: true,
            discord_ignore_bot_messages: true,
            discord_allow_multiple_links: true,
            discord_approver_only_feedback: true,
            discord_resolve_short_links: true,
            secrets_dpapi_enabled: cfg!(target_os = "windows"),
            twitch_enabled: false,
            twitch_client_id: String::new(),
            twitch_client_secret: String::new(),
            twitch_refresh_token: String::new(),
            twitch_broadcaster_id: String::new(),
            twitch_channel_login: String::new(),
            twitch_target_channel: String::new(),
            twitch_bot_client_id: String::new(),
            twitch_bot_refresh_token: String::new(),
            twitch_bot_user_id: String::new(),
            twitch_bot_login: String::new(),
            twitch_chat_enabled: true,
            twitch_chat_command: "!sr".to_string(),
            twitch_chat_role_policy: TwitchRolePolicy::Everyone,
            twitch_chat_playlist_id: String::new(),
            twitch_chat_playlist_name: String::new(),
            twitch_chat_playlists: Vec::new(),
            twitch_command_rules: Vec::new(),
            twitch_rewards_enabled: true,
            twitch_reward_filter: String::new(),
            twitch_rewards_playlist_id: String::new(),
            twitch_rewards_playlist_name: String::new(),
            twitch_rewards_playlists: Vec::new(),
            twitch_reward_rules: Vec::new(),
            twitch_auto_update_redemption: true,
            twitch_reply_in_chat: true,
            updater_manifest_url: String::new(),
            updater_check_on_startup: true,
            updater_include_beta: false,
            dedup_sensitivity: SensitivityPreset::Balanced,
            dedup_check_live_cache: true,
            dedup_fuzzy_threshold: 0.92,
            catchup_enabled_on_startup: true,
            catchup_bootstrap_policy: BootstrapPolicy::StartFromNow,
            catchup_bootstrap_backfill_limit: 50,
            app_paused: false,
            app_close_to_tray: true,
            ui_theme: UiTheme::Dark,
            ui_zoom_percent: 100,
            template_track_added: crate::config::template_defaults::TRACK_ADDED.to_string(),
            template_multi_playlist_summary:
                crate::config::template_defaults::MULTI_PLAYLIST_SUMMARY.to_string(),
            template_duplicate_flagged: crate::config::template_defaults::DUPLICATE_FLAGGED
                .to_string(),
            template_duplicate_approved: crate::config::template_defaults::DUPLICATE_APPROVED
                .to_string(),
            template_duplicate_rejected: crate::config::template_defaults::DUPLICATE_REJECTED
                .to_string(),
            template_no_route_fallback: crate::config::template_defaults::NO_ROUTE_FALLBACK
                .to_string(),
            template_spotify_error: crate::config::template_defaults::SPOTIFY_ERROR.to_string(),
            template_unauthorized_button: crate::config::template_defaults::UNAUTHORIZED_BUTTON
                .to_string(),
        }
    }
}

/// Complete initial payload loaded off the UI thread at startup.
#[derive(Debug, Clone)]
pub struct BootstrapPayload {
    pub settings: FullSettingsDraft,
    pub routing_rules: Vec<RoutingRule>,
    pub playlists: Vec<CachedPlaylist>,
    pub pending_approvals: Vec<PendingApprovalView>,
    pub history: Vec<TrackHistoryEntry>,
    pub history_total: i64,
    pub sync_states: Vec<ChannelSyncState>,
    pub db_path: String,
    pub data_dir: String,
    pub setup_needed: bool,
}

/// Commands sent from UI/Tray to the background Tokio worker.
#[derive(Debug, Clone)]
pub enum UiCommand {
    LoadBootstrap,
    SetPaused(bool),
    SaveSettings {
        draft: FullSettingsDraft,
        reload_services: bool,
    },
    TestSpotifyConnection {
        draft: Option<FullSettingsDraft>,
    },
    TestDiscordToken {
        token_override: Option<String>,
    },
    TestTwitchConnection {
        draft: Option<FullSettingsDraft>,
    },
    StartTwitchDeviceLogin {
        client_id: String,
    },
    StartTwitchBotLogin {
        client_id: String,
    },
    CancelTwitchDeviceLogin,
    DisconnectTwitch,
    DisconnectTwitchBot,
    FetchTwitchRewards,
    CheckForUpdates {
        manifest_url_override: Option<String>,
        include_beta: Option<bool>,
    },
    DownloadAndInstallUpdate {
        update: AvailableUpdate,
    },
    RefreshPlaylists,
    SyncPlaylistItems {
        playlist_id: String,
    },
    SyncAllRoutedPlaylists,
    CreateSpotifyPlaylist {
        name: String,
        description: Option<String>,
        public: bool,
    },
    RunCatchUpNow,
    RefreshApprovals,
    ResolveApproval {
        approval_id: i64,
        approve: bool,
        note: Option<String>,
    },
    QueryHistory {
        filter: HistoryFilterDto,
        limit: i64,
        offset: i64,
    },
    RetryFailedHistory {
        history_id: i64,
    },
    UpsertRoutingRule {
        id: Option<i64>,
        rule: NewRoutingRule,
    },
    DeleteRoutingRule {
        id: i64,
    },
    ExportHistoryCsv {
        filter: HistoryFilterDto,
        path: PathBuf,
    },
    ExportHistoryJson {
        filter: HistoryFilterDto,
        path: PathBuf,
    },
    ExportConfigBackup {
        include_secrets: bool,
        path: PathBuf,
    },
    ImportConfigBackup {
        replace_rules: bool,
        path: PathBuf,
    },
    OpenDataFolder,
    ReloadConfig,
    Shutdown,
}

/// Events emitted from the background Tokio worker to the UI.
#[derive(Debug, Clone)]
pub enum WorkerEvent {
    BootstrapLoaded(Result<Box<BootstrapPayload>, String>),
    StatusChanged(StatusSnapshot),
    SettingsSaved(Result<Box<FullSettingsDraft>, String>),
    SpotifyTestResult(Result<usize, String>),
    DiscordTestResult(Result<String, String>),
    TwitchTestResult(Result<String, String>),
    TwitchLoginCode {
        user_code: String,
        verification_uri: String,
    },
    TwitchLoginFinished(Result<String, String>),
    TwitchBotLoginCode {
        verification_uri: String,
    },
    TwitchBotLoginFinished(Result<String, String>),
    TwitchRewardsLoaded(Result<Vec<TwitchCustomReward>, String>),
    UpdateCheckResult(Result<Option<AvailableUpdate>, String>),
    UpdateInstallReady(Result<String, String>),
    PlaylistsLoaded(Vec<CachedPlaylist>),
    PlaylistsRefreshed(Result<usize, String>),
    PlaylistCreated(Result<CachedPlaylist, String>),
    PlaylistItemsSynced {
        playlist_id: String,
        result: Result<usize, String>,
    },
    RoutingRulesUpdated(Result<Vec<RoutingRule>, String>),
    ApprovalsLoaded(Vec<PendingApprovalView>),
    HistoryLoaded {
        rows: Vec<TrackHistoryEntry>,
        total: i64,
    },
    HistoryRecorded {
        history_id: i64,
    },
    ApprovalEnqueued {
        approval_id: i64,
    },
    ApprovalResolved {
        approval_id: i64,
        approved: bool,
        resolved_by: String,
    },
    CatchUpCompleted {
        channels_checked: usize,
        messages_processed: usize,
        errors: usize,
    },
    ExportCompleted {
        kind: String,
        path: String,
        result: Result<usize, String>,
    },
    BackupImported(Result<String, String>),
    Notification {
        level: String,
        message: String,
    },
}
