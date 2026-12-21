use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use chrono::Utc;
use serenity::http::Http;
use sqlx::SqlitePool;
use tokio::sync::{mpsc, watch, RwLock};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::config::SecretProtector;
use crate::db::{
    self, approval_repo, cache_repo, history_repo, routing_repo, settings_repo, sync_repo,
};
use crate::discord::{
    validate_token, BotEventHandler, CatchUpCoordinator, DiscordWorker, SerenityMessenger,
};
use crate::export::{
    build_config_backup, parse_config_backup, write_config_backup, write_history_csv,
    write_history_json,
};
use crate::pipeline::{normalize_title_artist, PipelineProcessor, SpotifyService};
use crate::spotify::{RefreshTokenStore, SpotifyClient, SpotifyEndpoints};
use crate::twitch::{
    await_loopback_callback, build_authorize_url_with_options, exchange_authorization_code,
    generate_oauth_state, generate_pkce_pair, is_safe_twitch_url, resolve_client_id,
    run_eventsub_worker, run_irc_worker, EventSubWorkerConfig, IrcWorkerConfig,
    TwitchAuthEndpoints, TwitchRefreshTokenStore, TwitchTokenManager, DEFAULT_TWITCH_SCOPES,
    TWITCH_AUTHORIZE_URL, TWITCH_CALLBACK_PATH, TWITCH_CALLBACK_PORT, TWITCH_REDIRECT_URI,
};
use crate::types::{
    setting_keys, BootstrapPayload, CachedPlaylist, CachedPlaylistItem, DiscordConnectionState,
    FullSettingsDraft, HistoryFilterDto, ResolvedByType, SecretString, SpotifyConnectionState,
    SpotifyCredentials, StatusSnapshot, TwitchConnectionState, TwitchCredentials, UiCommand,
    WorkerEvent,
};
use crate::updater;

struct SqliteRefreshTokenStore {
    pool: SqlitePool,
    protector: Arc<dyn SecretProtector>,
}

#[async_trait::async_trait]
impl RefreshTokenStore for SqliteRefreshTokenStore {
    async fn persist_refresh_token(&self, new_refresh_token: &str) -> Result<(), String> {
        settings_repo::save_spotify_refresh_token(
            &self.pool,
            new_refresh_token,
            self.protector.as_ref(),
        )
        .await
        .map_err(|e| e.to_string())
    }
}

struct SqliteTwitchRefreshTokenStore {
    pool: SqlitePool,
    protector: Arc<dyn SecretProtector>,
    superseded_tokens: Arc<tokio::sync::Mutex<HashSet<String>>>,
}

#[async_trait::async_trait]
impl TwitchRefreshTokenStore for SqliteTwitchRefreshTokenStore {
    async fn persist_refresh_token(&self, new_refresh_token: &str) -> Result<(), String> {
        if let Ok(Some(old)) = settings_repo::get_raw(
            &self.pool,
            setting_keys::TWITCH_REFRESH_TOKEN,
            self.protector.as_ref(),
        )
        .await
        {
            if !old.is_empty() && old != new_refresh_token {
                self.superseded_tokens.lock().await.insert(old);
            }
        }
        settings_repo::save_twitch_refresh_token(
            &self.pool,
            new_refresh_token,
            self.protector.as_ref(),
        )
        .await
        .map_err(|e| e.to_string())
    }
}

struct SqliteTwitchBotRefreshTokenStore {
    pool: SqlitePool,
    protector: Arc<dyn SecretProtector>,
    superseded_tokens: Arc<tokio::sync::Mutex<HashSet<String>>>,
}

#[async_trait::async_trait]
impl TwitchRefreshTokenStore for SqliteTwitchBotRefreshTokenStore {
    async fn persist_refresh_token(&self, new_refresh_token: &str) -> Result<(), String> {
        if let Ok(Some(old)) = settings_repo::get_raw(
            &self.pool,
            setting_keys::TWITCH_BOT_REFRESH_TOKEN,
            self.protector.as_ref(),
        )
        .await
        {
            if !old.is_empty() && old != new_refresh_token {
                self.superseded_tokens.lock().await.insert(old);
            }
        }
        settings_repo::save_twitch_bot_refresh_token(
            &self.pool,
            new_refresh_token,
            self.protector.as_ref(),
        )
        .await
        .map_err(|e| e.to_string())
    }
}

type SeededTwitchTokenSlot = Arc<tokio::sync::Mutex<Option<(String, i64)>>>;

/// Channel handles exposed to the `eframe` UI thread and tests.
pub struct WorkerChannels {
    pub cmd_tx: mpsc::Sender<UiCommand>,
    pub event_rx: mpsc::UnboundedReceiver<WorkerEvent>,
    pub status_rx: watch::Receiver<StatusSnapshot>,
}

/// Coordinates SQLite, Spotify client, Serenity Discord bot, catch-up runner,
/// exports/backups, and UI/tray command dispatch inside a single background Tokio supervisor.
pub struct BackgroundWorker {
    pool: SqlitePool,
    protector: Arc<dyn SecretProtector>,
    cmd_rx: mpsc::Receiver<UiCommand>,
    event_tx: mpsc::UnboundedSender<WorkerEvent>,
    status_tx: watch::Sender<StatusSnapshot>,
    cancel: CancellationToken,
    superseded_twitch_tokens: Arc<tokio::sync::Mutex<HashSet<String>>>,
    seeded_twitch_access: SeededTwitchTokenSlot,
    seeded_twitch_bot_access: SeededTwitchTokenSlot,
}

impl BackgroundWorker {
    /// Construct a new worker and return its paired UI channel handles.
    pub fn new(
        pool: SqlitePool,
        protector: Arc<dyn SecretProtector>,
        cancel: CancellationToken,
    ) -> (Self, WorkerChannels) {
        let (cmd_tx, cmd_rx) = mpsc::channel(128);
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let (status_tx, status_rx) = watch::channel(StatusSnapshot::default());

        let worker = Self {
            pool,
            protector,
            cmd_rx,
            event_tx,
            status_tx,
            cancel,
            superseded_twitch_tokens: Arc::new(tokio::sync::Mutex::new(HashSet::new())),
            seeded_twitch_access: Arc::new(tokio::sync::Mutex::new(None)),
            seeded_twitch_bot_access: Arc::new(tokio::sync::Mutex::new(None)),
        };
        let channels = WorkerChannels {
            cmd_tx,
            event_rx,
            status_rx,
        };
        (worker, channels)
    }

    /// Run the supervisor loop until [`UiCommand::Shutdown`] or `cancel` is triggered.
    pub async fn run(mut self) {
        let initial_pending = approval_repo::count_pending(&self.pool).await.unwrap_or(0);
        let initial_paused = settings_repo::get_bool(&self.pool, setting_keys::APP_PAUSED, false)
            .await
            .unwrap_or(false);
        self.status_tx.send_modify(|s| {
            s.pending_approvals = initial_pending;
            s.paused = initial_paused;
        });

        let mut active: Option<ActiveRuntime> = None;
        let mut twitch_login_cancel: Option<CancellationToken> = None;
        self.start_services_if_configured(&mut active).await;

        // Non-blocking startup update check (uses built-in GitHub Releases URL; honors Beta toggle).
        if let Ok(draft) =
            settings_repo::load_full_settings_draft(&self.pool, self.protector.as_ref()).await
        {
            let url = draft.updater_manifest_url.trim().to_string();
            let include_beta = draft.updater_include_beta;
            if draft.updater_check_on_startup {
                let event_tx = self.event_tx.clone();
                let status_tx = self.status_tx.clone();
                let cancel = self.cancel.clone();
                tokio::spawn(async move {
                    tokio::select! {
                        _ = cancel.cancelled() => {}
                        res = updater::check_for_update_with_channel(&url, env!("CARGO_PKG_VERSION"), include_beta) => {
                            if let Ok(Some(upd)) = &res {
                                status_tx.send_modify(|s| s.available_update = Some(upd.clone()));
                            }
                            if let Ok(maybe_upd) = res {
                                if maybe_upd.is_some() {
                                    let _ = event_tx.send(WorkerEvent::UpdateCheckResult(Ok(maybe_upd)));
                                }
                            }
                        }
                    }
                });
            }
        }

        loop {
            tokio::select! {
                _ = self.cancel.cancelled() => {
                    info!("background worker cancellation received");
                    break;
                }
                maybe_cmd = self.cmd_rx.recv() => {
                    let Some(cmd) = maybe_cmd else {
                        break;
                    };
                    match cmd {
                        UiCommand::Shutdown => {
                            info!("background worker received Shutdown command");
                            self.cancel.cancel();
                            break;
                        }
                        UiCommand::LoadBootstrap => {
                            let res = self.load_bootstrap().await;
                            let _ = self.event_tx.send(WorkerEvent::BootstrapLoaded(res.map(Box::new)));
                        }
                        UiCommand::SetPaused(paused) => {
                            if let Err(err) = settings_repo::set_bool(&self.pool, setting_keys::APP_PAUSED, paused).await {
                                self.notify("error", format!("Failed to update pause state: {err}"));
                            } else {
                                self.status_tx.send_modify(|s| s.paused = paused);
                                self.emit_status();
                            }
                        }
                        UiCommand::SaveSettings { mut draft, reload_services } => {
                            let prev_dpapi = self.protector.is_dpapi_enabled();
                            let desired_dpapi = draft.secrets_dpapi_enabled && cfg!(target_os = "windows");
                            if prev_dpapi != desired_dpapi {
                                self.protector.set_dpapi_enabled(desired_dpapi);
                            }

                            // Guard against a stale UI draft overwriting newly rotated Twitch refresh tokens.
                            {
                                let superseded = self.superseded_twitch_tokens.lock().await;
                                if superseded.contains(draft.twitch_refresh_token.trim()) {
                                    if let Ok(Some(current_rt)) = settings_repo::get_raw(
                                        &self.pool,
                                        setting_keys::TWITCH_REFRESH_TOKEN,
                                        self.protector.as_ref(),
                                    )
                                    .await
                                    {
                                        if !current_rt.trim().is_empty() {
                                            info!("preserved rotated Twitch broadcaster refresh token during SaveSettings");
                                            draft.twitch_refresh_token = current_rt;
                                        }
                                    }
                                }
                                if superseded.contains(draft.twitch_bot_refresh_token.trim()) {
                                    if let Ok(Some(current_rt)) = settings_repo::get_raw(
                                        &self.pool,
                                        setting_keys::TWITCH_BOT_REFRESH_TOKEN,
                                        self.protector.as_ref(),
                                    )
                                    .await
                                    {
                                        if !current_rt.trim().is_empty() {
                                            info!("preserved rotated Twitch bot refresh token during SaveSettings");
                                            draft.twitch_bot_refresh_token = current_rt;
                                        }
                                    }
                                }
                            }

                            match settings_repo::save_full_settings_draft(&self.pool, &draft, self.protector.as_ref()).await {
                                Ok(()) => {
                                    if prev_dpapi != desired_dpapi {
                                        match settings_repo::migrate_secret_protection(&self.pool, self.protector.as_ref()).await {
                                            Ok(n) => self.notify(
                                                "info",
                                                format!("Migrated {n} secret(s) to {}.", self.protector.scheme_name()),
                                            ),
                                            Err(err) => self.notify(
                                                "error",
                                                format!("Secret migration failed: {err}"),
                                            ),
                                        }
                                    }
                                    self.status_tx.send_modify(|s| s.paused = draft.app_paused);
                                    let _ = self.event_tx.send(WorkerEvent::SettingsSaved(Ok(Box::new(draft))));
                                    if reload_services {
                                        if let Some(prev) = active.take() {
                                            prev.stop().await;
                                        }
                                        self.start_services_if_configured(&mut active).await;
                                    }
                                    self.emit_status();
                                }
                                Err(err) => {
                                    // Roll back protector mode if DB write failed.
                                    self.protector.set_dpapi_enabled(prev_dpapi);
                                    let _ = self.event_tx.send(WorkerEvent::SettingsSaved(Err(err.to_string())));
                                }
                            }
                        }
                        UiCommand::TestSpotifyConnection { draft } => {
                            let res = self.test_spotify(draft.as_ref()).await;
                            let _ = self.event_tx.send(WorkerEvent::SpotifyTestResult(res));
                        }
                        UiCommand::TestDiscordToken { token_override } => {
                            let res = self.test_discord(token_override.as_deref()).await;
                            let _ = self.event_tx.send(WorkerEvent::DiscordTestResult(res));
                        }
                        UiCommand::TestTwitchConnection { draft } => {
                            let res = self.test_twitch(draft.as_ref()).await;
                            let _ = self.event_tx.send(WorkerEvent::TwitchTestResult(res));
                        }
                        UiCommand::StartTwitchDeviceLogin { client_id } => {
                            if let Some(prev_cancel) = twitch_login_cancel.take() {
                                prev_cancel.cancel();
                            }
                            let resolved_cid = resolve_client_id(&client_id);
                            let login_cancel = self.cancel.child_token();
                            twitch_login_cancel = Some(login_cancel.clone());
                            let pool = self.pool.clone();
                            let protector = self.protector.clone();
                            let event_tx = self.event_tx.clone();
                            let seeded_slot = self.seeded_twitch_access.clone();
                            tokio::spawn(async move {
                                run_twitch_pkce_login(
                                    pool,
                                    protector,
                                    event_tx,
                                    resolved_cid,
                                    seeded_slot,
                                    false,
                                    login_cancel,
                                )
                                .await;
                            });
                        }
                        UiCommand::StartTwitchBotLogin { client_id } => {
                            if let Some(prev_cancel) = twitch_login_cancel.take() {
                                prev_cancel.cancel();
                            }
                            let resolved_cid = resolve_client_id(&client_id);
                            let login_cancel = self.cancel.child_token();
                            twitch_login_cancel = Some(login_cancel.clone());
                            let pool = self.pool.clone();
                            let protector = self.protector.clone();
                            let event_tx = self.event_tx.clone();
                            let seeded_slot = self.seeded_twitch_bot_access.clone();
                            tokio::spawn(async move {
                                run_twitch_pkce_login(
                                    pool,
                                    protector,
                                    event_tx,
                                    resolved_cid,
                                    seeded_slot,
                                    true,
                                    login_cancel,
                                )
                                .await;
                            });
                        }
                        UiCommand::CancelTwitchDeviceLogin => {
                            if let Some(prev_cancel) = twitch_login_cancel.take() {
                                prev_cancel.cancel();
                            }
                        }
                        UiCommand::DisconnectTwitch => {
                            if let Some(prev_cancel) = twitch_login_cancel.take() {
                                prev_cancel.cancel();
                            }
                            self.superseded_twitch_tokens.lock().await.clear();
                            *self.seeded_twitch_access.lock().await = None;
                            let _ = settings_repo::set_secret(&self.pool, setting_keys::TWITCH_REFRESH_TOKEN, "", self.protector.as_ref()).await;
                            let _ = settings_repo::set_plain(&self.pool, setting_keys::TWITCH_BROADCASTER_ID, "").await;
                            let _ = settings_repo::set_plain(&self.pool, setting_keys::TWITCH_CHANNEL_LOGIN, "").await;
                            if let Some(prev) = active.take() {
                                prev.stop().await;
                            }
                            self.start_services_if_configured(&mut active).await;
                            if let Ok(boot) = self.load_bootstrap().await {
                                let _ = self.event_tx.send(WorkerEvent::BootstrapLoaded(Ok(Box::new(boot))));
                            }
                            self.notify("info", "Signed out of Twitch Broadcaster account.".to_string());
                        }
                        UiCommand::DisconnectTwitchBot => {
                            if let Some(prev_cancel) = twitch_login_cancel.take() {
                                prev_cancel.cancel();
                            }
                            *self.seeded_twitch_bot_access.lock().await = None;
                            let _ = settings_repo::set_secret(&self.pool, setting_keys::TWITCH_BOT_REFRESH_TOKEN, "", self.protector.as_ref()).await;
                            let _ = settings_repo::set_plain(&self.pool, setting_keys::TWITCH_BOT_USER_ID, "").await;
                            let _ = settings_repo::set_plain(&self.pool, setting_keys::TWITCH_BOT_LOGIN, "").await;
                            if let Some(prev) = active.take() {
                                prev.stop().await;
                            }
                            self.start_services_if_configured(&mut active).await;
                            if let Ok(boot) = self.load_bootstrap().await {
                                let _ = self.event_tx.send(WorkerEvent::BootstrapLoaded(Ok(Box::new(boot))));
                            }
                            self.notify("info", "Signed out of Twitch Bot account.".to_string());
                        }
                        UiCommand::FetchTwitchRewards => {
                            let mgr_opt = active.as_ref().and_then(|rt| rt.twitch_auth.clone());
                            let pool = self.pool.clone();
                            let protector = self.protector.clone();
                            let event_tx = self.event_tx.clone();
                            let superseded = self.superseded_twitch_tokens.clone();
                            tokio::spawn(async move {
                                let res = async {
                                    let creds = settings_repo::load_twitch_credentials(&pool, protector.as_ref())
                                        .await
                                        .map_err(|e| e.to_string())?;
                                    if creds.broadcaster_id.trim().is_empty() {
                                        return Err("Sign in with Twitch first to fetch Channel Points rewards.".to_string());
                                    }
                                    let mgr = if let Some(m) = mgr_opt {
                                        m
                                    } else {
                                        let store: Arc<dyn TwitchRefreshTokenStore> = Arc::new(SqliteTwitchRefreshTokenStore {
                                            pool: pool.clone(),
                                            protector: protector.clone(),
                                            superseded_tokens: superseded,
                                        });
                                        Arc::new(TwitchTokenManager::new(
                                            creds.clone(),
                                            TwitchAuthEndpoints::default(),
                                            Some(store),
                                        )?)
                                    };
                                    mgr.list_custom_rewards(&creds.broadcaster_id).await
                                }
                                .await;
                                let _ = event_tx.send(WorkerEvent::TwitchRewardsLoaded(res));
                            });
                        }
                        UiCommand::CheckForUpdates { manifest_url_override, include_beta } => {
                            let raw_url = if let Some(u) = manifest_url_override {
                                u
                            } else {
                                settings_repo::get_raw(
                                    &self.pool,
                                    setting_keys::UPDATER_MANIFEST_URL,
                                    self.protector.as_ref(),
                                )
                                .await
                                .ok()
                                .flatten()
                                .unwrap_or_default()
                            };
                            let beta = match include_beta {
                                Some(b) => b,
                                None => settings_repo::get_bool(
                                    &self.pool,
                                    setting_keys::UPDATER_INCLUDE_BETA,
                                    false,
                                )
                                .await
                                .unwrap_or(false),
                            };
                            let event_tx = self.event_tx.clone();
                            let status_tx = self.status_tx.clone();
                            tokio::spawn(async move {
                                let res = updater::check_for_update_with_channel(
                                    &raw_url,
                                    env!("CARGO_PKG_VERSION"),
                                    beta,
                                )
                                .await;
                                if let Ok(ref maybe_upd) = res {
                                    status_tx.send_modify(|s| s.available_update = maybe_upd.clone());
                                }
                                let _ = event_tx.send(WorkerEvent::UpdateCheckResult(res));
                            });
                        }
                        UiCommand::DownloadAndInstallUpdate { update } => {
                            let event_tx = self.event_tx.clone();
                            tokio::spawn(async move {
                                let dest_dir = std::env::temp_dir().join("SpottyPlaylistUpdates");
                                let res = match updater::download_and_verify_update(&update, &dest_dir).await {
                                    Ok(path) => match updater::launch_silent_update_and_relaunch(&path, &update.download_url) {
                                        Ok(()) => Ok(format!(
                                            "Installing v{} silently — SpottyPlaylist will restart automatically...",
                                            update.version
                                        )),
                                        Err(e) => Err(e),
                                    },
                                    Err(e) => Err(e),
                                };
                                let _ = event_tx.send(WorkerEvent::UpdateInstallReady(res));
                            });
                        }
                        UiCommand::RefreshPlaylists => {
                            if let Some(rt) = &active {
                                let res = refresh_playlists_cache(&self.pool, rt.spotify.as_ref()).await;
                                if let Ok(list) = cache_repo::list_playlists(&self.pool).await {
                                    let _ = self.event_tx.send(WorkerEvent::PlaylistsLoaded(list));
                                }
                                let _ = self.event_tx.send(WorkerEvent::PlaylistsRefreshed(res));
                            } else {
                                let _ = self.event_tx.send(WorkerEvent::PlaylistsRefreshed(
                                    Err("Spotify client is not configured".to_string()),
                                ));
                            }
                        }
                        UiCommand::CreateSpotifyPlaylist { name, description, public } => {
                            if let Some(rt) = &active {
                                match rt.spotify.create_playlist(&name, description.as_deref(), public).await {
                                    Ok(pl) => {
                                        let cached = CachedPlaylist {
                                            playlist_id: pl.playlist_id,
                                            name: pl.name,
                                            description: pl.description,
                                            is_public: pl.is_public,
                                            item_count: pl.item_count as i64,
                                            snapshot_id: pl.snapshot_id,
                                            last_synced_at: Utc::now().to_rfc3339(),
                                        };
                                        let _ = cache_repo::upsert_playlists(&self.pool, std::slice::from_ref(&cached)).await;
                                        if let Ok(list) = cache_repo::list_playlists(&self.pool).await {
                                            let _ = self.event_tx.send(WorkerEvent::PlaylistsLoaded(list));
                                        }
                                        let _ = self.event_tx.send(WorkerEvent::PlaylistCreated(Ok(cached)));
                                    }
                                    Err(err) => {
                                        let _ = self.event_tx.send(WorkerEvent::PlaylistCreated(Err(err.to_string())));
                                    }
                                }
                            } else {
                                let _ = self.event_tx.send(WorkerEvent::PlaylistCreated(
                                    Err("Spotify client is not configured".to_string()),
                                ));
                            }
                        }
                        UiCommand::SyncPlaylistItems { playlist_id } => {
                            if let Some(rt) = &active {
                                let res = sync_single_playlist_items(&self.pool, rt.spotify.as_ref(), &playlist_id).await;
                                let _ = self.event_tx.send(WorkerEvent::PlaylistItemsSynced {
                                    playlist_id,
                                    result: res,
                                });
                            } else {
                                let _ = self.event_tx.send(WorkerEvent::PlaylistItemsSynced {
                                    playlist_id,
                                    result: Err("Spotify client is not configured".to_string()),
                                });
                            }
                        }
                        UiCommand::SyncAllRoutedPlaylists => {
                            if let Some(rt) = &active {
                                let rules = routing_repo::list_all(&self.pool).await.unwrap_or_default();
                                let unique_ids: HashSet<String> = rules
                                    .into_iter()
                                    .filter(|r| r.enabled)
                                    .map(|r| r.target_playlist_id)
                                    .collect();
                                let mut synced_total = 0_usize;
                                let mut errors = 0_usize;
                                for pid in unique_ids {
                                    match sync_single_playlist_items(&self.pool, rt.spotify.as_ref(), &pid).await {
                                        Ok(n) => synced_total += n,
                                        Err(_) => errors += 1,
                                    }
                                }
                                let msg = if errors == 0 {
                                    format!("Synced {synced_total} cached tracks across routed playlists.")
                                } else {
                                    format!("Synced {synced_total} tracks ({errors} playlist(s) failed).")
                                };
                                self.notify(if errors == 0 { "info" } else { "warn" }, msg);
                            } else {
                                self.notify("warn", "Spotify client is not configured.".to_string());
                            }
                        }
                        UiCommand::RunCatchUpNow => {
                            if let Some(rt) = &active {
                                let catchup = rt.catchup.clone();
                                let cancel = rt.cancel.clone();
                                tokio::spawn(async move {
                                    catchup.run_all_channels(cancel).await;
                                });
                            } else {
                                self.notify("warn", "Configure Spotify and Discord before running catch-up.".to_string());
                            }
                        }
                        UiCommand::RefreshApprovals => {
                            match approval_repo::list_pending(&self.pool).await {
                                Ok(list) => {
                                    self.status_tx.send_modify(|s| s.pending_approvals = list.len() as u64);
                                    let _ = self.event_tx.send(WorkerEvent::ApprovalsLoaded(list));
                                }
                                Err(err) => self.notify("error", format!("Failed to load approvals: {err}")),
                            }
                        }
                        UiCommand::ResolveApproval { approval_id, approve, note } => {
                            if let Some(rt) = &active {
                                if let Err(err) = rt.pipeline.resolve_approval_named(
                                    approval_id,
                                    approve,
                                    ResolvedByType::LocalUi,
                                    None,
                                    Some("Local UI"),
                                    note.as_deref(),
                                ).await {
                                    self.notify("error", format!("Failed to resolve approval #{approval_id}: {err}"));
                                }
                            } else if !approve {
                                match approval_repo::resolve_approval_atomic_named(
                                    &self.pool,
                                    approval_id,
                                    false,
                                    ResolvedByType::LocalUi,
                                    None,
                                    Some("Local UI"),
                                    note.as_deref(),
                                ).await {
                                    Ok(_) => {
                                        let _ = self.event_tx.send(WorkerEvent::ApprovalResolved {
                                            approval_id,
                                            approved: false,
                                            resolved_by: "LOCAL_UI".to_string(),
                                        });
                                    }
                                    Err(err) => self.notify("error", format!("Failed to reject approval: {err}")),
                                }
                            } else {
                                self.notify("warn", "Configure Spotify before approving tracks.".to_string());
                            }
                        }
                        UiCommand::QueryHistory { filter, limit, offset } => {
                            match (
                                history_repo::list_filtered(&self.pool, &filter, limit, offset).await,
                                history_repo::count_filtered(&self.pool, &filter).await,
                            ) {
                                (Ok(rows), Ok(total)) => {
                                    let _ = self.event_tx.send(WorkerEvent::HistoryLoaded { rows, total });
                                }
                                (Err(e), _) | (_, Err(e)) => {
                                    self.notify("error", format!("Failed to query history: {e}"));
                                }
                            }
                        }
                        UiCommand::RetryFailedHistory { history_id } => {
                            if let Some(rt) = &active {
                                if let Err(err) = rt.pipeline.retry_failed_history(history_id).await {
                                    self.notify("error", format!("Retry failed for record #{history_id}: {err}"));
                                } else {
                                    self.notify("info", format!("Retried and added record #{history_id}."));
                                }
                            }
                        }
                        UiCommand::UpsertRoutingRule { id, rule } => {
                            let op = match id {
                                Some(existing_id) => routing_repo::update_rule(&self.pool, existing_id, &rule).await.map(|_| existing_id),
                                None => routing_repo::insert_rule(&self.pool, &rule).await,
                            };
                            match op {
                                Ok(_) => {
                                    let list = routing_repo::list_all(&self.pool).await.map_err(|e| e.to_string());
                                    let _ = self.event_tx.send(WorkerEvent::RoutingRulesUpdated(list));
                                    self.notify("info", "Routing rule saved.".to_string());
                                }
                                Err(err) => {
                                    self.notify("error", format!("Failed to save rule: {err}"));
                                }
                            }
                        }
                        UiCommand::DeleteRoutingRule { id } => {
                            match routing_repo::delete_rule(&self.pool, id).await {
                                Ok(()) => {
                                    let list = routing_repo::list_all(&self.pool).await.map_err(|e| e.to_string());
                                    let _ = self.event_tx.send(WorkerEvent::RoutingRulesUpdated(list));
                                    self.notify("info", "Routing rule deleted.".to_string());
                                }
                                Err(err) => {
                                    self.notify("error", format!("Failed to delete rule: {err}"));
                                }
                            }
                        }
                        UiCommand::ExportHistoryCsv { filter, path } => {
                            let res = match history_repo::list_all_filtered(&self.pool, &filter).await {
                                Ok(rows) => write_history_csv(&path, &rows),
                                Err(err) => Err(err.to_string()),
                            };
                            let _ = self.event_tx.send(WorkerEvent::ExportCompleted {
                                kind: "CSV".to_string(),
                                path: path.display().to_string(),
                                result: res,
                            });
                        }
                        UiCommand::ExportHistoryJson { filter, path } => {
                            let res = match history_repo::list_all_filtered(&self.pool, &filter).await {
                                Ok(rows) => write_history_json(&path, &rows),
                                Err(err) => Err(err.to_string()),
                            };
                            let _ = self.event_tx.send(WorkerEvent::ExportCompleted {
                                kind: "JSON".to_string(),
                                path: path.display().to_string(),
                                result: res,
                            });
                        }
                        UiCommand::ExportConfigBackup { include_secrets, path } => {
                            let res = async {
                                let settings = settings_repo::export_settings(
                                    &self.pool,
                                    include_secrets,
                                    self.protector.as_ref(),
                                )
                                .await
                                .map_err(|e| e.to_string())?;
                                let rules = routing_repo::list_all(&self.pool)
                                    .await
                                    .map_err(|e| e.to_string())?;
                                let bundle = build_config_backup(settings, &rules, include_secrets);
                                write_config_backup(&path, &bundle)
                            }
                            .await;
                            let _ = self.event_tx.send(WorkerEvent::ExportCompleted {
                                kind: "Backup".to_string(),
                                path: path.display().to_string(),
                                result: res,
                            });
                        }
                        UiCommand::ImportConfigBackup { replace_rules, path } => {
                            let res = async {
                                let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
                                let backup = parse_config_backup(&text)?;
                                let (sc, rc) = settings_repo::import_backup_atomic(
                                    &self.pool,
                                    &backup.settings,
                                    &backup.routing_rules,
                                    replace_rules,
                                    self.protector.as_ref(),
                                )
                                .await
                                .map_err(|e| e.to_string())?;
                                Ok::<String, String>(format!(
                                    "Imported {sc} setting(s) and {rc} routing rule(s)."
                                ))
                            }
                            .await;
                            if res.is_ok() {
                                if let Some(prev) = active.take() {
                                    prev.stop().await;
                                }
                                self.start_services_if_configured(&mut active).await;
                                if let Ok(boot) = self.load_bootstrap().await {
                                    let _ = self.event_tx.send(WorkerEvent::BootstrapLoaded(Ok(Box::new(boot))));
                                }
                            }
                            let _ = self.event_tx.send(WorkerEvent::BackupImported(res));
                        }
                        UiCommand::OpenDataFolder => {
                            match db::default_data_dir() {
                                Ok(dir) => {
                                    if let Err(err) = open_folder_native(&dir) {
                                        self.notify("error", format!("Could not open folder: {err}"));
                                    }
                                }
                                Err(err) => self.notify("error", format!("Data folder unavailable: {err}")),
                            }
                        }
                        UiCommand::ReloadConfig => {
                            if let Some(prev) = active.take() {
                                prev.stop().await;
                            }
                            self.start_services_if_configured(&mut active).await;
                        }
                    }
                }
            }
        }

        if let Some(c) = twitch_login_cancel.take() {
            c.cancel();
        }
        if let Some(rt) = active.take() {
            rt.stop().await;
        }
    }

    async fn load_bootstrap(&self) -> Result<BootstrapPayload, String> {
        let settings = settings_repo::load_full_settings_draft(&self.pool, self.protector.as_ref())
            .await
            .map_err(|e| e.to_string())?;
        let routing_rules = routing_repo::list_all(&self.pool)
            .await
            .map_err(|e| e.to_string())?;
        let playlists = cache_repo::list_playlists(&self.pool)
            .await
            .map_err(|e| e.to_string())?;
        let pending_approvals = approval_repo::list_pending(&self.pool)
            .await
            .map_err(|e| e.to_string())?;
        let filter = HistoryFilterDto::default();
        let history = history_repo::list_filtered(&self.pool, &filter, 200, 0)
            .await
            .map_err(|e| e.to_string())?;
        let history_total = history_repo::count_filtered(&self.pool, &filter)
            .await
            .map_err(|e| e.to_string())?;
        let sync_states = sync_repo::list_all_channel_states(&self.pool)
            .await
            .map_err(|e| e.to_string())?;
        let db_path = db::default_db_path()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let data_dir = db::default_data_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_default();

        let creds_missing = settings.spotify_client_id.trim().is_empty()
            || settings.spotify_client_secret.trim().is_empty()
            || settings.spotify_refresh_token.trim().is_empty()
            || settings.discord_bot_token.trim().is_empty();
        let setup_needed = !settings.setup_completed || creds_missing;

        Ok(BootstrapPayload {
            settings,
            routing_rules,
            playlists,
            pending_approvals,
            history,
            history_total,
            sync_states,
            db_path,
            data_dir,
            setup_needed,
        })
    }

    async fn start_services_if_configured(&self, slot: &mut Option<ActiveRuntime>) {
        let spotify_creds =
            match settings_repo::load_spotify_credentials(&self.pool, self.protector.as_ref()).await
            {
                Ok(c) => c,
                Err(err) => {
                    warn!(error = %err, "failed to load Spotify credentials");
                    return;
                }
            };

        if !spotify_creds.is_complete() {
            self.status_tx
                .send_modify(|s| s.spotify = SpotifyConnectionState::NotConfigured);
            info!("Spotify credentials not configured yet");
            return;
        }

        let store: Arc<dyn RefreshTokenStore> = Arc::new(SqliteRefreshTokenStore {
            pool: self.pool.clone(),
            protector: self.protector.clone(),
        });
        let spotify_client = match SpotifyClient::new(
            spotify_creds,
            SpotifyEndpoints::default(),
            Some(store),
        ) {
            Ok(c) => Arc::new(c),
            Err(err) => {
                self.status_tx
                    .send_modify(|s| s.spotify = SpotifyConnectionState::Error(err.to_string()));
                warn!(error = %err, "failed to build Spotify client");
                return;
            }
        };

        self.status_tx
            .send_modify(|s| s.spotify = SpotifyConnectionState::Refreshing);
        let test_res = tokio::select! {
            _ = self.cancel.cancelled() => return,
            res = spotify_client.test_connection() => res,
        };
        match test_res {
            Ok(total) => {
                info!(playlists = total, "Spotify silent auth verified");
                self.status_tx
                    .send_modify(|s| s.spotify = SpotifyConnectionState::Ready);
                let _ = refresh_playlists_cache(&self.pool, spotify_client.as_ref()).await;
                if let Ok(list) = cache_repo::list_playlists(&self.pool).await {
                    let _ = self.event_tx.send(WorkerEvent::PlaylistsLoaded(list));
                }
            }
            Err(err) => {
                warn!(error = %err, "Spotify silent auth failed");
                let msg = err.to_string();
                self.status_tx.send_modify(|s| {
                    if matches!(err, crate::error::SpotifyError::AuthExpired(_)) {
                        s.spotify = SpotifyConnectionState::AuthExpired(msg);
                    } else {
                        s.spotify = SpotifyConnectionState::Error(msg);
                    }
                });
            }
        }

        let discord_creds =
            match settings_repo::load_discord_credentials(&self.pool, self.protector.as_ref()).await
            {
                Ok(c) => c,
                Err(err) => {
                    warn!(error = %err, "failed to load Discord credentials");
                    return;
                }
            };

        let child_cancel = self.cancel.child_token();
        let http_slot: Arc<RwLock<Option<Arc<Http>>>> = Arc::new(RwLock::new(None));
        let messenger = Arc::new(SerenityMessenger::new(http_slot.clone()));
        let spotify_svc: Arc<dyn SpotifyService> = spotify_client;

        let pipeline = Arc::new(PipelineProcessor::new(
            self.pool.clone(),
            spotify_svc.clone(),
            messenger,
            self.event_tx.clone(),
            self.status_tx.clone(),
        ));
        let catchup = Arc::new(CatchUpCoordinator::new(
            self.pool.clone(),
            http_slot.clone(),
            pipeline.clone(),
            self.event_tx.clone(),
            self.status_tx.clone(),
        ));

        let discord_task = if discord_creds.is_complete() {
            let handler = BotEventHandler::new(
                self.pool.clone(),
                http_slot,
                pipeline.clone(),
                catchup.clone(),
                self.status_tx.clone(),
                child_cancel.clone(),
            );
            let discord_worker = DiscordWorker::new(discord_creds.bot_token, self.status_tx.clone());
            let c = child_cancel.clone();
            Some(tokio::spawn(async move {
                if let Err(err) = discord_worker.run_with_handler(handler, c).await {
                    warn!(error = %err, "Discord gateway worker stopped");
                }
            }))
        } else {
            self.status_tx
                .send_modify(|s| s.discord = DiscordConnectionState::NotConfigured);
            info!("Discord bot token not configured yet");
            None
        };

        // Start Twitch EventSub (Broadcaster Channel Points) and/or IRC (Bot or Broadcaster Chat Commands).
        let mut twitch_tasks: Vec<JoinHandle<()>> = Vec::new();
        let mut twitch_auth_handle: Option<Arc<TwitchTokenManager>> = None;
        match settings_repo::load_full_settings_draft(&self.pool, self.protector.as_ref()).await {
            Ok(draft) if draft.twitch_enabled => {
                // Build optional Broadcaster token manager (required for Channel Points).
                let broadcaster_mgr = if !draft.twitch_client_id.trim().is_empty()
                    && !draft.twitch_refresh_token.trim().is_empty()
                {
                    let twitch_creds = TwitchCredentials {
                        client_id: draft.twitch_client_id.trim().to_string(),
                        client_secret: SecretString::new(draft.twitch_client_secret.trim().to_string()),
                        refresh_token: SecretString::new(draft.twitch_refresh_token.trim().to_string()),
                        broadcaster_id: draft.twitch_broadcaster_id.trim().to_string(),
                        channel_login: draft.twitch_channel_login.trim().to_string(),
                    };
                    let twitch_store: Arc<dyn TwitchRefreshTokenStore> =
                        Arc::new(SqliteTwitchRefreshTokenStore {
                            pool: self.pool.clone(),
                            protector: self.protector.clone(),
                            superseded_tokens: self.superseded_twitch_tokens.clone(),
                        });
                    match TwitchTokenManager::new(
                        twitch_creds,
                        TwitchAuthEndpoints::default(),
                        Some(twitch_store),
                    ) {
                        Ok(mgr) => {
                            if let Some((tok, exp)) = self.seeded_twitch_access.lock().await.take()
                            {
                                mgr.seed_access_token(tok, exp).await;
                            }
                            Some(Arc::new(mgr))
                        }
                        Err(err) => {
                            self.status_tx
                                .send_modify(|s| s.twitch = TwitchConnectionState::AuthError(err));
                            None
                        }
                    }
                } else {
                    None
                };

                // Build optional separate Bot token manager (posts chat replies as bot account!).
                let bot_mgr = if !draft.twitch_bot_refresh_token.trim().is_empty() {
                    let bot_cid = resolve_client_id(&draft.twitch_bot_client_id);
                    let bot_creds = TwitchCredentials {
                        client_id: bot_cid,
                        client_secret: SecretString::new(String::new()),
                        refresh_token: SecretString::new(draft.twitch_bot_refresh_token.trim().to_string()),
                        broadcaster_id: draft.twitch_bot_user_id.trim().to_string(),
                        channel_login: draft.twitch_bot_login.trim().to_string(),
                    };
                    let bot_store: Arc<dyn TwitchRefreshTokenStore> =
                        Arc::new(SqliteTwitchBotRefreshTokenStore {
                            pool: self.pool.clone(),
                            protector: self.protector.clone(),
                            superseded_tokens: self.superseded_twitch_tokens.clone(),
                        });
                    match TwitchTokenManager::new(
                        bot_creds,
                        TwitchAuthEndpoints::default(),
                        Some(bot_store),
                    ) {
                        Ok(mgr) => {
                            if let Some((tok, exp)) =
                                self.seeded_twitch_bot_access.lock().await.take()
                            {
                                mgr.seed_access_token(tok, exp).await;
                            }
                            Some(Arc::new(mgr))
                        }
                        Err(err) => {
                            warn!(error = %err, "failed to initialize Twitch bot token manager");
                            None
                        }
                    }
                } else {
                    None
                };

                twitch_auth_handle = broadcaster_mgr.clone();

                let mut broadcaster_id = draft.twitch_broadcaster_id.trim().to_string();
                let mut channel_login = draft.twitch_channel_login.trim().to_string();
                if let Some(ref mgr) = broadcaster_mgr {
                    self.status_tx
                        .send_modify(|s| s.twitch = TwitchConnectionState::Connecting);
                    if broadcaster_id.is_empty() || channel_login.is_empty() {
                        if let Ok((id, login)) = mgr.validate_credentials().await {
                            if broadcaster_id.is_empty() {
                                broadcaster_id = id.clone();
                                let _ = settings_repo::set_plain(
                                    &self.pool,
                                    setting_keys::TWITCH_BROADCASTER_ID,
                                    &id,
                                )
                                .await;
                            }
                            if channel_login.is_empty() {
                                channel_login = login.clone();
                                let _ = settings_repo::set_plain(
                                    &self.pool,
                                    setting_keys::TWITCH_CHANNEL_LOGIN,
                                    &login,
                                )
                                .await;
                            }
                        }
                    }

                    // Auto-fetch Channel Points custom rewards for the Broadcaster account.
                    if !broadcaster_id.is_empty() {
                        let r_mgr = mgr.clone();
                        let r_bid = broadcaster_id.clone();
                        let r_tx = self.event_tx.clone();
                        tokio::spawn(async move {
                            if let Ok(list) = r_mgr.list_custom_rewards(&r_bid).await {
                                let _ = r_tx.send(WorkerEvent::TwitchRewardsLoaded(Ok(list)));
                            }
                        });
                    }

                    let active_reward_rules: Vec<_> = draft
                        .twitch_reward_rules
                        .iter()
                        .filter(|r| r.enabled && !r.playlists.is_empty())
                        .cloned()
                        .collect();
                    if draft.twitch_rewards_enabled
                        && !broadcaster_id.is_empty()
                        && !active_reward_rules.is_empty()
                    {
                        let cfg = EventSubWorkerConfig {
                            broadcaster_id: broadcaster_id.clone(),
                            channel_login: channel_login.clone(),
                            reward_rules: active_reward_rules,
                            auto_update_redemption: draft.twitch_auto_update_redemption,
                        };
                        let t_mgr = mgr.clone();
                        let t_pipe = pipeline.clone();
                        let t_status = self.status_tx.clone();
                        let t_cancel = child_cancel.clone();
                        twitch_tasks.push(tokio::spawn(async move {
                            run_eventsub_worker(t_mgr, t_pipe, t_status, cfg, t_cancel).await;
                        }));
                    }
                }

                // IRC chat commands prefer the separate Bot account, falling back to Broadcaster.
                let chat_auth = bot_mgr.clone().or_else(|| broadcaster_mgr.clone());
                let chat_login = if bot_mgr.is_some() && !draft.twitch_bot_login.trim().is_empty() {
                    draft.twitch_bot_login.trim().to_string()
                } else {
                    channel_login.clone()
                };
                let target_channel = {
                    let override_ch = draft
                        .twitch_target_channel
                        .trim()
                        .trim_start_matches('#')
                        .to_lowercase();
                    if !override_ch.is_empty() {
                        override_ch
                    } else if !channel_login.is_empty() {
                        channel_login.clone()
                    } else {
                        chat_login.clone()
                    }
                };

                let active_cmd_rules: Vec<_> = draft
                    .twitch_command_rules
                    .iter()
                    .filter(|r| r.enabled && !r.command.trim().is_empty() && !r.playlists.is_empty())
                    .cloned()
                    .collect();
                if draft.twitch_chat_enabled
                    && !target_channel.is_empty()
                    && !chat_login.is_empty()
                    && !active_cmd_rules.is_empty()
                {
                    if let Some(t_mgr) = chat_auth {
                        let cfg = IrcWorkerConfig {
                            channel_login: target_channel,
                            bot_login: chat_login,
                            command_rules: active_cmd_rules,
                            reply_in_chat: draft.twitch_reply_in_chat,
                        };
                        let t_pipe = pipeline.clone();
                        let t_status = self.status_tx.clone();
                        let t_cancel = child_cancel.clone();
                        twitch_tasks.push(tokio::spawn(async move {
                            run_irc_worker(t_mgr, t_pipe, t_status, cfg, t_cancel).await;
                        }));
                    }
                }

                if twitch_tasks.is_empty() {
                    self.status_tx
                        .send_modify(|s| s.twitch = TwitchConnectionState::NotConfigured);
                }
            }
            Ok(_) => {
                self.status_tx
                    .send_modify(|s| s.twitch = TwitchConnectionState::Disabled);
            }
            Err(err) => {
                warn!(error = %err, "failed to load Twitch settings");
            }
        }

        self.emit_status();
        *slot = Some(ActiveRuntime {
            spotify: spotify_svc,
            pipeline,
            catchup,
            cancel: child_cancel,
            discord_task,
            twitch_tasks,
            twitch_auth: twitch_auth_handle,
        });
    }

    async fn test_spotify(&self, draft: Option<&FullSettingsDraft>) -> Result<usize, String> {
        let creds = if let Some(d) = draft {
            SpotifyCredentials {
                client_id: d.spotify_client_id.trim().to_string(),
                client_secret: SecretString::new(d.spotify_client_secret.trim().to_string()),
                refresh_token: SecretString::new(d.spotify_refresh_token.trim().to_string()),
                market: {
                    let m = d.spotify_market.trim();
                    if m.is_empty() {
                        None
                    } else {
                        Some(m.to_string())
                    }
                },
            }
        } else {
            settings_repo::load_spotify_credentials(&self.pool, self.protector.as_ref())
                .await
                .map_err(|e| e.to_string())?
        };
        let store: Arc<dyn RefreshTokenStore> = Arc::new(SqliteRefreshTokenStore {
            pool: self.pool.clone(),
            protector: self.protector.clone(),
        });
        let client = SpotifyClient::new(creds, SpotifyEndpoints::default(), Some(store))
            .map_err(|e| e.to_string())?;
        client.test_connection().await.map_err(|e| e.to_string())
    }

    async fn test_discord(&self, token_override: Option<&str>) -> Result<String, String> {
        let token = if let Some(raw) = token_override {
            SecretString::new(raw.trim().to_string())
        } else {
            settings_repo::load_discord_credentials(&self.pool, self.protector.as_ref())
                .await
                .map_err(|e| e.to_string())?
                .bot_token
        };
        validate_token(&token).await.map_err(|e| e.to_string())
    }

    async fn test_twitch(&self, draft: Option<&FullSettingsDraft>) -> Result<String, String> {
        let creds = if let Some(d) = draft {
            TwitchCredentials {
                client_id: d.twitch_client_id.trim().to_string(),
                client_secret: SecretString::new(d.twitch_client_secret.trim().to_string()),
                refresh_token: SecretString::new(d.twitch_refresh_token.trim().to_string()),
                broadcaster_id: d.twitch_broadcaster_id.trim().to_string(),
                channel_login: d.twitch_channel_login.trim().to_string(),
            }
        } else {
            settings_repo::load_twitch_credentials(&self.pool, self.protector.as_ref())
                .await
                .map_err(|e| e.to_string())?
        };
        let store: Arc<dyn TwitchRefreshTokenStore> = Arc::new(SqliteTwitchRefreshTokenStore {
            pool: self.pool.clone(),
            protector: self.protector.clone(),
            superseded_tokens: self.superseded_twitch_tokens.clone(),
        });
        let mgr = TwitchTokenManager::new(creds, TwitchAuthEndpoints::default(), Some(store))?;
        let (id, login) = mgr.validate_credentials().await?;
        let _ = settings_repo::set_plain(&self.pool, setting_keys::TWITCH_BROADCASTER_ID, &id).await;
        let _ =
            settings_repo::set_plain(&self.pool, setting_keys::TWITCH_CHANNEL_LOGIN, &login).await;
        Ok(format!("{login} (id: {id})"))
    }

    fn emit_status(&self) {
        let snap = self.status_tx.borrow().clone();
        let _ = self.event_tx.send(WorkerEvent::StatusChanged(snap));
    }

    fn notify(&self, level: &str, message: String) {
        let _ = self.event_tx.send(WorkerEvent::Notification {
            level: level.to_string(),
            message,
        });
    }
}

struct ActiveRuntime {
    spotify: Arc<dyn SpotifyService>,
    pipeline: Arc<PipelineProcessor>,
    catchup: Arc<CatchUpCoordinator>,
    cancel: CancellationToken,
    discord_task: Option<JoinHandle<()>>,
    twitch_tasks: Vec<JoinHandle<()>>,
    twitch_auth: Option<Arc<TwitchTokenManager>>,
}

impl ActiveRuntime {
    async fn stop(self) {
        self.cancel.cancel();
        if let Some(mut handle) = self.discord_task {
            let abort_handle = handle.abort_handle();
            match tokio::time::timeout(std::time::Duration::from_secs(3), &mut handle).await {
                Ok(_) => {}
                Err(_) => {
                    warn!("Discord worker task did not stop within 3s; aborting");
                    abort_handle.abort();
                }
            }
        }
        for mut handle in self.twitch_tasks {
            let abort_handle = handle.abort_handle();
            match tokio::time::timeout(std::time::Duration::from_secs(3), &mut handle).await {
                Ok(_) => {}
                Err(_) => {
                    warn!("Twitch worker task did not stop within 3s; aborting");
                    abort_handle.abort();
                }
            }
        }
    }
}

async fn refresh_playlists_cache(
    pool: &SqlitePool,
    spotify: &dyn SpotifyService,
) -> Result<usize, String> {
    let summaries = spotify
        .list_my_playlists()
        .await
        .map_err(|e| e.to_string())?;
    let now = Utc::now().to_rfc3339();
    let cached: Vec<CachedPlaylist> = summaries
        .into_iter()
        .map(|p| CachedPlaylist {
            playlist_id: p.playlist_id,
            name: p.name,
            description: p.description,
            is_public: p.is_public,
            item_count: p.item_count as i64,
            snapshot_id: p.snapshot_id,
            last_synced_at: now.clone(),
        })
        .collect();
    let count = cached.len();
    cache_repo::upsert_playlists(pool, &cached)
        .await
        .map_err(|e| e.to_string())?;
    Ok(count)
}

async fn sync_single_playlist_items(
    pool: &SqlitePool,
    spotify: &dyn SpotifyService,
    playlist_id: &str,
) -> Result<usize, String> {
    let items = spotify
        .list_playlist_items(playlist_id)
        .await
        .map_err(|e| e.to_string())?;
    let preset = settings_repo::get_dedup_sensitivity(pool)
        .await
        .map_err(|e| e.to_string())?;
    let now = Utc::now().to_rfc3339();

    let cached_items: Vec<CachedPlaylistItem> = items
        .into_iter()
        .map(|it| CachedPlaylistItem {
            playlist_id: playlist_id.to_string(),
            track_id: it.track.track_id,
            isrc: it.track.isrc,
            normalized_title_artist: normalize_title_artist(
                &it.track.title,
                &it.track.primary_artist,
                preset,
            ),
            title: it.track.title,
            primary_artist: it.track.primary_artist,
            added_at: it.added_at,
            synced_at: now.clone(),
        })
        .collect();

    let count = cached_items.len();
    cache_repo::replace_playlist_items(pool, playlist_id, &cached_items)
        .await
        .map_err(|e| e.to_string())?;
    Ok(count)
}

fn open_folder_native(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(dir)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::process::Command::new("xdg-open")
            .arg(dir)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

async fn run_twitch_pkce_login(
    pool: SqlitePool,
    protector: Arc<dyn SecretProtector>,
    event_tx: mpsc::UnboundedSender<WorkerEvent>,
    client_id: String,
    seeded_access_slot: SeededTwitchTokenSlot,
    is_bot_account: bool,
    cancel: CancellationToken,
) {
    let finish_err = |msg: String| {
        if is_bot_account {
            let _ = event_tx.send(WorkerEvent::TwitchBotLoginFinished(Err(msg)));
        } else {
            let _ = event_tx.send(WorkerEvent::TwitchLoginFinished(Err(msg)));
        }
    };

    let endpoints = TwitchAuthEndpoints::default();
    let http = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(12))
        .user_agent(concat!("SpottyPlaylist/", env!("CARGO_PKG_VERSION")))
        .build()
    {
        Ok(c) => c,
        Err(err) => {
            finish_err(format!("Failed to build HTTP client: {err}"));
            return;
        }
    };

    let pkce = match generate_pkce_pair() {
        Ok(p) => p,
        Err(err) => {
            finish_err(err);
            return;
        }
    };
    let state = match generate_oauth_state() {
        Ok(s) => s,
        Err(err) => {
            finish_err(err);
            return;
        }
    };

    let scopes = if is_bot_account {
        "chat:read chat:edit"
    } else {
        DEFAULT_TWITCH_SCOPES
    };

    let auth_url = match build_authorize_url_with_options(
        TWITCH_AUTHORIZE_URL,
        &client_id,
        TWITCH_REDIRECT_URI,
        scopes,
        &pkce.challenge,
        &state,
        true, // Always show Twitch account switcher so Broadcaster & Bot can differ!
    ) {
        Ok(u) => u,
        Err(err) => {
            finish_err(err);
            return;
        }
    };

    let callback_future = await_loopback_callback(
        TWITCH_CALLBACK_PORT,
        TWITCH_CALLBACK_PATH,
        &state,
        cancel,
        std::time::Duration::from_secs(300),
    );

    if is_safe_twitch_url(&auth_url) {
        if let Err(err) = open_twitch_browser_url(&auth_url) {
            warn!(error = %err, "could not auto-open browser for Twitch sign-in");
        }
    }

    if is_bot_account {
        let _ = event_tx.send(WorkerEvent::TwitchBotLoginCode {
            verification_uri: auth_url,
        });
    } else {
        let _ = event_tx.send(WorkerEvent::TwitchLoginCode {
            user_code: String::new(),
            verification_uri: auth_url,
        });
    }

    let code = match callback_future.await {
        Ok(c) => c,
        Err(err) => {
            finish_err(err);
            return;
        }
    };

    let (access_token, refresh_token, expires_in) = match exchange_authorization_code(
        &http,
        &endpoints.token_url,
        &client_id,
        &code,
        &pkce.verifier,
        TWITCH_REDIRECT_URI,
    )
    .await
    {
        Ok(toks) => toks,
        Err(err) => {
            finish_err(err);
            return;
        }
    };

    let users_res = http
        .get(&endpoints.users_url)
        .header("Client-Id", client_id.trim())
        .bearer_auth(&access_token)
        .send()
        .await;

    let (user_id, login) = match users_res {
        Ok(r) if r.status().is_success() => {
            let body = r.text().await.unwrap_or_default();
            match serde_json::from_str::<serde_json::Value>(&body) {
                Ok(v) => {
                    let id = v
                        .pointer("/data/0/id")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let login = v
                        .pointer("/data/0/login")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if id.is_empty() || login.is_empty() {
                        finish_err("Could not read Twitch user profile.".to_string());
                        return;
                    }
                    (id, login)
                }
                Err(err) => {
                    finish_err(format!("Invalid Twitch user response: {err}"));
                    return;
                }
            }
        }
        Ok(r) => {
            finish_err(format!("Twitch user lookup failed (HTTP {})", r.status()));
            return;
        }
        Err(err) => {
            finish_err(format!("Twitch user lookup error: {err}"));
            return;
        }
    };

    let _ = settings_repo::set_bool(&pool, setting_keys::TWITCH_ENABLED, true).await;
    if is_bot_account {
        let _ = settings_repo::set_plain(&pool, setting_keys::TWITCH_BOT_CLIENT_ID, client_id.trim()).await;
        let _ = settings_repo::set_secret(
            &pool,
            setting_keys::TWITCH_BOT_REFRESH_TOKEN,
            &refresh_token,
            protector.as_ref(),
        )
        .await;
        let _ = settings_repo::set_plain(&pool, setting_keys::TWITCH_BOT_USER_ID, &user_id).await;
        let _ = settings_repo::set_plain(&pool, setting_keys::TWITCH_BOT_LOGIN, &login).await;
        *seeded_access_slot.lock().await = Some((access_token, expires_in));
        info!(bot_login = %login, "Twitch Bot PKCE loopback login completed");
        let _ = event_tx.send(WorkerEvent::TwitchBotLoginFinished(Ok(login)));
    } else {
        let _ = settings_repo::set_plain(&pool, setting_keys::TWITCH_CLIENT_ID, client_id.trim()).await;
        let _ = settings_repo::set_secret(
            &pool,
            setting_keys::TWITCH_CLIENT_SECRET,
            "",
            protector.as_ref(),
        )
        .await;
        let _ = settings_repo::set_secret(
            &pool,
            setting_keys::TWITCH_REFRESH_TOKEN,
            &refresh_token,
            protector.as_ref(),
        )
        .await;
        let _ = settings_repo::set_plain(&pool, setting_keys::TWITCH_BROADCASTER_ID, &user_id).await;
        let _ = settings_repo::set_plain(&pool, setting_keys::TWITCH_CHANNEL_LOGIN, &login).await;
        *seeded_access_slot.lock().await = Some((access_token, expires_in));
        info!(channel = %login, "Twitch Broadcaster PKCE loopback login completed");
        let _ = event_tx.send(WorkerEvent::TwitchLoginFinished(Ok(login)));
    }
}

fn open_twitch_browser_url(url: &str) -> Result<(), String> {
    if !is_safe_twitch_url(url) {
        return Err("Refusing to open non-Twitch URL".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}
