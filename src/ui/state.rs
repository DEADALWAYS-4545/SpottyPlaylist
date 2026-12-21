use std::collections::HashMap;
use std::time::Instant;

use crate::config::TemplateContext;
use crate::types::{
    AvailableUpdate, CachedPlaylist, ChannelSyncState, DuplicateReason, FullSettingsDraft,
    HistoryFilterDto, PendingApprovalView, RoutingMode, RoutingRule, StatusSnapshot,
    SubmissionSource, SubmissionStatus, TrackHistoryEntry, TwitchCustomReward, UiTheme,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppView {
    SetupWizard,
    ApprovalQueue,
    HistoryLog,
    RoutingRules,
    TwitchMapping,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Spotify,
    Discord,
    Twitch,
    DedupAndCatchup,
    ReplyTemplates,
    AppearanceAndTray,
    BackupAndMaintenance,
    Updates,
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub level: String,
    pub message: String,
    pub created_at: Instant,
}

/// Editable draft form for adding/updating a routing rule.
#[derive(Debug, Clone)]
pub struct RoutingRuleDraft {
    pub editing_id: Option<i64>,
    pub discord_guild_id: String,
    pub discord_channel_id: String,
    pub discord_channel_name: String,
    pub rule_mode: RoutingMode,
    pub prefix: String,
    pub is_fallback: bool,
    pub target_playlist_id: String,
    pub target_playlist_name: String,
    pub priority: i64,
    pub enabled: bool,
    pub playlist_search: String,
}

impl Default for RoutingRuleDraft {
    fn default() -> Self {
        Self {
            editing_id: None,
            discord_guild_id: String::new(),
            discord_channel_id: String::new(),
            discord_channel_name: String::new(),
            rule_mode: RoutingMode::OneToOne,
            prefix: String::new(),
            is_fallback: false,
            target_playlist_id: String::new(),
            target_playlist_name: String::new(),
            priority: 100,
            enabled: true,
            playlist_search: String::new(),
        }
    }
}

/// Modal state for creating a new Spotify playlist via `POST /v1/me/playlists`.
#[derive(Debug, Clone, Default)]
pub struct CreatePlaylistModal {
    pub open: bool,
    pub name: String,
    pub description: String,
    pub public: bool,
}

/// Central non-blocking view-model held strictly on the GUI thread.
pub struct UiState {
    pub active_view: AppView,
    pub sidebar_collapsed: bool,
    pub previous_theme: UiTheme,
    pub settings_tab: SettingsTab,
    pub wizard_step: usize,
    pub bootstrap_loaded: bool,
    pub setup_needed: bool,

    pub status: StatusSnapshot,
    pub settings: FullSettingsDraft,
    pub settings_dirty: bool,
    pub settings_dirty_since: Option<Instant>,
    pub auto_save_in_flight: bool,
    pub last_auto_save_msg: Option<String>,
    pub settings_status_msg: Option<String>,

    // Secret field reveal toggles
    pub show_spotify_secret: bool,
    pub show_spotify_refresh: bool,
    pub show_discord_token: bool,
    pub show_twitch_secret: bool,
    pub show_twitch_refresh: bool,
    pub new_approver_id: String,
    pub new_approver_username: String,
    pub new_approver_role_id: String,

    // Connection test & updater results
    pub spotify_test_status: Option<Result<usize, String>>,
    pub discord_test_status: Option<Result<String, String>>,
    pub twitch_test_status: Option<Result<String, String>>,
    pub twitch_login_pending: Option<(String, String)>, // (user_code, verification_uri)
    pub twitch_login_starting: bool,
    pub twitch_login_error: Option<String>,
    pub twitch_bot_login_pending: Option<String>,
    pub twitch_bot_login_starting: bool,
    pub twitch_bot_login_error: Option<String>,
    pub twitch_rewards: Vec<TwitchCustomReward>,
    pub twitch_rewards_loading: bool,
    pub twitch_rewards_error: Option<String>,
    pub update_check_status: Option<Result<Option<AvailableUpdate>, String>>,
    pub update_downloading: bool,
    pub dismissed_update_version: Option<String>,
    pub twitch_chat_pl_search: String,
    pub twitch_rewards_pl_search: String,

    // Cached data from background worker
    pub routing_rules: Vec<RoutingRule>,
    pub routing_draft: RoutingRuleDraft,
    pub create_playlist_modal: CreatePlaylistModal,
    pub playlists: Vec<CachedPlaylist>,
    pub pending_approvals: Vec<PendingApprovalView>,
    pub approval_notes: HashMap<i64, String>,
    pub approval_playlist_filter: Option<String>,
    pub approval_reason_filter: Option<DuplicateReason>,
    pub selected_approval_idx: usize,

    pub history_rows: Vec<TrackHistoryEntry>,
    pub history_total: i64,
    pub history_filter: HistoryFilterDto,
    pub history_page: usize,
    pub selected_history_id: Option<i64>,

    pub sync_states: Vec<ChannelSyncState>,
    pub db_path: String,
    pub data_dir: String,
    pub backup_include_secrets: bool,
    pub backup_replace_rules: bool,

    pub toasts: Vec<Toast>,
    pub quitting: bool,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            active_view: AppView::ApprovalQueue,
            sidebar_collapsed: false,
            previous_theme: UiTheme::Dark,
            settings_tab: SettingsTab::Spotify,
            wizard_step: 0,
            bootstrap_loaded: false,
            setup_needed: false,
            status: StatusSnapshot::default(),
            settings: FullSettingsDraft::default(),
            settings_dirty: false,
            settings_dirty_since: None,
            auto_save_in_flight: false,
            last_auto_save_msg: None,
            settings_status_msg: None,
            show_spotify_secret: false,
            show_spotify_refresh: false,
            show_discord_token: false,
            show_twitch_secret: false,
            show_twitch_refresh: false,
            new_approver_id: String::new(),
            new_approver_username: String::new(),
            new_approver_role_id: String::new(),
            spotify_test_status: None,
            discord_test_status: None,
            twitch_test_status: None,
            twitch_login_pending: None,
            twitch_login_starting: false,
            twitch_login_error: None,
            twitch_bot_login_pending: None,
            twitch_bot_login_starting: false,
            twitch_bot_login_error: None,
            twitch_rewards: Vec::new(),
            twitch_rewards_loading: false,
            twitch_rewards_error: None,
            update_check_status: None,
            update_downloading: false,
            dismissed_update_version: None,
            twitch_chat_pl_search: String::new(),
            twitch_rewards_pl_search: String::new(),
            routing_rules: Vec::new(),
            routing_draft: RoutingRuleDraft::default(),
            create_playlist_modal: CreatePlaylistModal::default(),
            playlists: Vec::new(),
            pending_approvals: Vec::new(),
            approval_notes: HashMap::new(),
            approval_playlist_filter: None,
            approval_reason_filter: None,
            selected_approval_idx: 0,
            history_rows: Vec::new(),
            history_total: 0,
            history_filter: HistoryFilterDto::default(),
            history_page: 0,
            selected_history_id: None,
            sync_states: Vec::new(),
            db_path: String::new(),
            data_dir: String::new(),
            backup_include_secrets: false,
            backup_replace_rules: false,
            toasts: Vec::new(),
            quitting: false,
        }
    }
}

impl UiState {
    pub fn push_toast(&mut self, level: impl Into<String>, message: impl Into<String>) {
        self.toasts.push(Toast {
            level: level.into(),
            message: message.into(),
            created_at: Instant::now(),
        });
        if self.toasts.len() > 5 {
            self.toasts.remove(0);
        }
    }

    pub fn prune_toasts(&mut self) {
        self.toasts.retain(|t| t.created_at.elapsed().as_secs() < 6);
    }

    /// Return filtered pending approval items based on active queue filters.
    pub fn filtered_approvals(&self) -> Vec<&PendingApprovalView> {
        self.pending_approvals
            .iter()
            .filter(|item| {
                if let Some(ref pid) = self.approval_playlist_filter {
                    if &item.target_playlist_id != pid {
                        return false;
                    }
                }
                if let Some(reason) = self.approval_reason_filter {
                    if item.duplicate_reason != reason {
                        return false;
                    }
                }
                true
            })
            .collect()
    }

    pub fn selected_history_entry(&self) -> Option<&TrackHistoryEntry> {
        let id = self.selected_history_id?;
        self.history_rows.iter().find(|r| r.id == id)
    }

    pub fn toggle_high_contrast(&mut self) {
        if self.settings.ui_theme == UiTheme::HighContrast {
            self.settings.ui_theme = if self.previous_theme == UiTheme::HighContrast {
                UiTheme::Dark
            } else {
                self.previous_theme
            };
        } else {
            self.previous_theme = self.settings.ui_theme;
            self.settings.ui_theme = UiTheme::HighContrast;
        }
        self.settings_dirty = true;
    }
}

/// Sample track context used by the live reply template preview in Settings.
pub fn sample_template_context() -> TemplateContext {
    TemplateContext {
        track_title: "Dreams".to_string(),
        artist: "Fleetwood Mac".to_string(),
        all_artists: "Fleetwood Mac".to_string(),
        album: "Rumours".to_string(),
        playlist_name: "Community Rock".to_string(),
        playlist_list: "Community Mix, Weekend Radio".to_string(),
        date: "2026-12-19".to_string(),
        track_url: "https://open.spotify.com/track/0ofHAoxe9vBkTCp2UQIavz".to_string(),
        matched_title: "Dreams - 2004 Remaster".to_string(),
        matched_artist: "Fleetwood Mac".to_string(),
        duplicate_reason: "ISRC match".to_string(),
        prefix: "!rock".to_string(),
        pending_count: 3,
        error_summary: "Spotify rate limit reached".to_string(),
    }
}

pub fn status_label(status: SubmissionStatus) -> (&'static str, &'static str) {
    match status {
        SubmissionStatus::Added => ("✓", "ADDED"),
        SubmissionStatus::PendingApproval => ("◷", "PENDING_APPROVAL"),
        SubmissionStatus::Rejected => ("✕", "REJECTED"),
    }
}

pub fn source_label(source: SubmissionSource) -> &'static str {
    match source {
        SubmissionSource::Live => "LIVE",
        SubmissionSource::Catchup => "CATCHUP",
    }
}
