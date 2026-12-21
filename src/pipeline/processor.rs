use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use sqlx::SqlitePool;
use tokio::sync::{mpsc, watch, Mutex};
use tracing::{debug, info, warn};

use crate::config::{render_template, ReplyTemplates, TemplateContext};
use crate::db::approval_repo::{self, NewApprovalEntry};
use crate::db::settings_repo;
use crate::db::{cache_repo, history_repo, routing_repo};
use crate::error::{AppError, DbError, SpotifyError};
use crate::pipeline::dedup::{check_duplicate, normalize_title_artist};
use crate::pipeline::parser::parse_message;
use crate::pipeline::router::{resolve_routes, RouteOutcome, RouteTarget};
use crate::pipeline::shortlink::{extract_short_links, resolve_short_link};
use crate::spotify::{PlaylistSummary, SpotifyClient, SpotifyPlaylistItem, MAX_ITEMS_BATCH_SIZE};
use crate::types::{
    CachedPlaylistItem, DuplicateReason, NewTrackHistory, PlaylistTarget, ResolvedByType,
    SpotifyAddState, StatusSnapshot, SubmissionSource, SubmissionStatus, SubmitterPlatform,
    TrackMetadata, WorkerEvent,
};

/// Abstract Spotify service used by [`PipelineProcessor`] (implemented by [`SpotifyClient`]).
#[async_trait]
pub trait SpotifyService: Send + Sync {
    async fn get_track(&self, track_id: &str) -> Result<TrackMetadata, SpotifyError>;
    async fn add_playlist_items(
        &self,
        playlist_id: &str,
        track_uris: &[String],
    ) -> Result<Vec<Option<String>>, SpotifyError>;
    async fn list_my_playlists(&self) -> Result<Vec<PlaylistSummary>, SpotifyError>;
    async fn create_playlist(
        &self,
        name: &str,
        description: Option<&str>,
        public: bool,
    ) -> Result<PlaylistSummary, SpotifyError>;
    async fn list_playlist_items(
        &self,
        playlist_id: &str,
    ) -> Result<Vec<SpotifyPlaylistItem>, SpotifyError>;
}

#[async_trait]
impl SpotifyService for SpotifyClient {
    async fn get_track(&self, track_id: &str) -> Result<TrackMetadata, SpotifyError> {
        SpotifyClient::get_track(self, track_id).await
    }

    async fn add_playlist_items(
        &self,
        playlist_id: &str,
        track_uris: &[String],
    ) -> Result<Vec<Option<String>>, SpotifyError> {
        SpotifyClient::add_playlist_items(self, playlist_id, track_uris).await
    }

    async fn list_my_playlists(&self) -> Result<Vec<PlaylistSummary>, SpotifyError> {
        SpotifyClient::list_my_playlists(self).await
    }

    async fn create_playlist(
        &self,
        name: &str,
        description: Option<&str>,
        public: bool,
    ) -> Result<PlaylistSummary, SpotifyError> {
        SpotifyClient::create_playlist(self, name, description, public).await
    }

    async fn list_playlist_items(
        &self,
        playlist_id: &str,
    ) -> Result<Vec<SpotifyPlaylistItem>, SpotifyError> {
        SpotifyClient::list_playlist_items(self, playlist_id).await
    }
}

/// Abstract Discord messaging surface used by [`PipelineProcessor`].
/// Allows full end-to-end testing without connecting to Discord's live gateway.
#[async_trait]
pub trait DiscordMessenger: Send + Sync {
    async fn send_reply(
        &self,
        channel_id: &str,
        reply_to_message_id: &str,
        content: &str,
    ) -> Result<String, String>;

    async fn send_approval_prompt(
        &self,
        channel_id: &str,
        reply_to_message_id: &str,
        approval_id: i64,
        content: &str,
    ) -> Result<String, String>;

    async fn edit_approval_prompt_resolved(
        &self,
        channel_id: &str,
        message_id: &str,
        content: &str,
    ) -> Result<(), String>;

    async fn delete_message(&self, channel_id: &str, message_id: &str) -> Result<(), String>;
}

/// Transport-agnostic Discord message passed into the unified submission pipeline.
#[derive(Debug, Clone)]
pub struct SubmissionInput {
    pub discord_message_id: String,
    pub discord_channel_id: String,
    pub discord_guild_id: Option<String>,
    pub discord_channel_name: String,
    /// Stored strictly locally in SQLite; never sent to Spotify or public replies.
    pub discord_user_id: String,
    pub submitter_platform: SubmitterPlatform,
    /// Display name captured locally (Discord global/username or Twitch display name).
    pub submitter_name: String,
    pub is_bot: bool,
    pub content: String,
    pub submitted_at: String,
    pub source: SubmissionSource,
}

/// Outcome summary for a single processed Discord message.
#[derive(Debug, Clone, Default)]
pub struct MessageProcessReport {
    pub tracks_found: usize,
    pub added_count: usize,
    pub pending_count: usize,
    pub failed_count: usize,
    pub skipped_idempotent: usize,
    pub deleted_source_message: bool,
}

/// Outcome summary for a batched catch-up run.
#[derive(Debug, Clone, Default)]
pub struct CatchupBatchReport {
    pub messages_processed: usize,
    pub added_count: usize,
    pub pending_count: usize,
    pub failed_count: usize,
    pub spotify_batch_calls: usize,
}

/// Result of attempting to resolve an approval queue entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalOutcome {
    ApprovedSynced,
    ApprovedSpotifyFailed(String),
    Rejected,
    AlreadyResolved,
}

/// Internal staged clean submission awaiting batched `POST /v1/playlists/{id}/items`.
struct StagedCleanAdd {
    history_id: i64,
    msg_index: usize,
    target: RouteTarget,
    track: TrackMetadata,
    canonical_url: String,
    spotify_state: SpotifyAddState,
    error_summary: Option<String>,
}

struct MessageOutcomeBuffer {
    input: SubmissionInput,
    had_actionable_item: bool,
    reply_ok_so_far: bool,
    added_targets: Vec<(RouteTarget, TrackMetadata, String)>,
    failed_targets: Vec<(RouteTarget, TrackMetadata, String, String)>,
    pending_count_in_msg: usize,
}

/// Unified `LIVE` / `CATCHUP` submission pipeline & approval resolver.
pub struct PipelineProcessor {
    pool: SqlitePool,
    spotify: Arc<dyn SpotifyService>,
    messenger: Arc<dyn DiscordMessenger>,
    event_tx: mpsc::UnboundedSender<WorkerEvent>,
    status_tx: watch::Sender<StatusSnapshot>,
    playlist_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl PipelineProcessor {
    pub fn new(
        pool: SqlitePool,
        spotify: Arc<dyn SpotifyService>,
        messenger: Arc<dyn DiscordMessenger>,
        event_tx: mpsc::UnboundedSender<WorkerEvent>,
        status_tx: watch::Sender<StatusSnapshot>,
    ) -> Self {
        Self {
            pool,
            spotify,
            messenger,
            event_tx,
            status_tx,
            playlist_locks: Mutex::new(HashMap::new()),
        }
    }

    async fn lock_for_playlist(&self, playlist_id: &str) -> Arc<Mutex<()>> {
        let mut map = self.playlist_locks.lock().await;
        map.entry(playlist_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    /// Process a single message (used directly by `LIVE` Discord events).
    pub async fn process_message(
        &self,
        input: SubmissionInput,
    ) -> Result<MessageProcessReport, AppError> {
        let mut report = MessageProcessReport::default();
        let settings = settings_repo::load_runtime_settings(&self.pool).await?;
        let templates = ReplyTemplates::load(&self.pool).await?;

        if settings.paused {
            debug!(message_id = %input.discord_message_id, "ingestion paused; skipping message");
            return Ok(report);
        }
        if input.is_bot && settings.ignore_bot_messages {
            return Ok(report);
        }

        let content = expand_short_links(&input.content, settings.resolve_short_links).await;
        let parsed = parse_message(&content, settings.allow_multiple_links);
        if parsed.tracks.is_empty() {
            return Ok(report);
        }
        report.tracks_found = parsed.tracks.len();

        let rules =
            routing_repo::list_enabled_for_channel(&self.pool, &input.discord_channel_id).await?;
        let targets = match resolve_routes(&rules, parsed.prefix.as_deref()) {
            RouteOutcome::Matched(t) => t,
            RouteOutcome::NoPrefixMatch { attempted_prefix } => {
                if settings.reply_to_submissions {
                    if let Some(prefix) = attempted_prefix {
                        let ctx = TemplateContext {
                            prefix,
                            date: short_date(&input.submitted_at),
                            ..TemplateContext::default()
                        };
                        let text = render_template(&templates.no_route_fallback, &ctx);
                        let _ = self
                            .messenger
                            .send_reply(&input.discord_channel_id, &input.discord_message_id, &text)
                            .await;
                    }
                }
                return Ok(report);
            }
            RouteOutcome::NoRulesForChannel => return Ok(report),
        };

        let mut msg_buf = MessageOutcomeBuffer {
            input: input.clone(),
            had_actionable_item: false,
            reply_ok_so_far: true,
            added_targets: Vec::new(),
            failed_targets: Vec::new(),
            pending_count_in_msg: 0,
        };

        let mut staged_adds: Vec<StagedCleanAdd> = Vec::new();

        for parsed_track in &parsed.tracks {
            let track = match self.spotify.get_track(&parsed_track.track_id).await {
                Ok(t) => t,
                Err(err) => {
                    warn!(
                        track_id = %parsed_track.track_id,
                        error = %err,
                        "failed to fetch Spotify track metadata"
                    );
                    report.failed_count += 1;
                    msg_buf.reply_ok_so_far = false;
                    continue;
                }
            };

            let norm_key = normalize_title_artist(
                &track.title,
                &track.primary_artist,
                settings.dedup_sensitivity,
            );

            for target in &targets {
                let pl_lock = self.lock_for_playlist(&target.target_playlist_id).await;
                let _guard = pl_lock.lock().await;

                match self
                    .stage_single_submission(
                        &input,
                        parsed_track.raw_match.clone(),
                        parsed_track.canonical_url.clone(),
                        track.clone(),
                        &norm_key,
                        target.clone(),
                        &settings,
                        &templates,
                    )
                    .await?
                {
                    StageResult::SkippedIdempotent => {
                        report.skipped_idempotent += 1;
                    }
                    StageResult::PendingApproval { prompt_sent } => {
                        msg_buf.had_actionable_item = true;
                        msg_buf.pending_count_in_msg += 1;
                        if !prompt_sent {
                            msg_buf.reply_ok_so_far = false;
                        }
                        report.pending_count += 1;
                    }
                    StageResult::CleanStaged(history_id) => {
                        msg_buf.had_actionable_item = true;
                        staged_adds.push(StagedCleanAdd {
                            history_id,
                            msg_index: 0,
                            target: target.clone(),
                            track: track.clone(),
                            canonical_url: parsed_track.canonical_url.clone(),
                            spotify_state: SpotifyAddState::Queued,
                            error_summary: None,
                        });
                    }
                }
            }
        }

        // Flush clean additions grouped by playlist (batched up to 100 URIs).
        let _ = self.flush_staged_adds(&mut staged_adds).await?;

        for add in staged_adds {
            match add.spotify_state {
                SpotifyAddState::Synced => {
                    report.added_count += 1;
                    msg_buf
                        .added_targets
                        .push((add.target, add.track, add.canonical_url));
                }
                _ => {
                    report.failed_count += 1;
                    msg_buf.reply_ok_so_far = false;
                    msg_buf.failed_targets.push((
                        add.target,
                        add.track,
                        add.canonical_url,
                        add.error_summary
                            .unwrap_or_else(|| "Spotify add failed".to_string()),
                    ));
                }
            }
        }

        self.finalize_message_reply_and_delete(
            &mut msg_buf,
            settings.reply_to_submissions,
            settings.auto_delete_message,
            &templates,
        )
        .await;
        report.deleted_source_message = msg_buf.had_actionable_item
            && settings.auto_delete_message
            && msg_buf.reply_ok_so_far;

        self.refresh_pending_badge().await;
        Ok(report)
    }

    /// Process a submission routed directly to a single target playlist (convenience wrapper).
    pub async fn process_direct_target(
        &self,
        input: SubmissionInput,
        target_playlist_id: &str,
        target_playlist_name: &str,
    ) -> Result<MessageProcessReport, AppError> {
        let targets = [PlaylistTarget {
            playlist_id: target_playlist_id.to_string(),
            playlist_name: target_playlist_name.to_string(),
        }];
        self.process_direct_targets(input, &targets).await
    }

    /// Process a submission routed directly to one or more target playlists (used by Twitch
    /// Channel Points redemptions and Twitch chat commands). Reuses URL parsing, short-link
    /// expansion, 3-tier dedup, local history, approval queue, and Spotify `/items` batching
    /// without attempting Discord channel replies or deletes.
    pub async fn process_direct_targets(
        &self,
        input: SubmissionInput,
        target_playlists: &[PlaylistTarget],
    ) -> Result<MessageProcessReport, AppError> {
        let mut report = MessageProcessReport::default();
        let valid_targets: Vec<RouteTarget> = target_playlists
            .iter()
            .filter(|t| !t.playlist_id.trim().is_empty())
            .map(|t| RouteTarget {
                rule_id: 0,
                target_playlist_id: t.playlist_id.trim().to_string(),
                target_playlist_name: if t.playlist_name.trim().is_empty() {
                    t.playlist_id.trim().to_string()
                } else {
                    t.playlist_name.trim().to_string()
                },
                matched_prefix: None,
                used_fallback: false,
            })
            .collect();
        if valid_targets.is_empty() {
            return Ok(report);
        }

        let settings = settings_repo::load_runtime_settings(&self.pool).await?;
        let templates = ReplyTemplates::load(&self.pool).await?;

        if settings.paused {
            debug!(message_id = %input.discord_message_id, "ingestion paused; skipping direct target submission");
            return Ok(report);
        }

        let content = expand_short_links(&input.content, settings.resolve_short_links).await;
        let parsed = parse_message(&content, settings.allow_multiple_links);
        if parsed.tracks.is_empty() {
            return Ok(report);
        }
        report.tracks_found = parsed.tracks.len();

        let mut staged_adds: Vec<StagedCleanAdd> = Vec::new();
        for parsed_track in &parsed.tracks {
            let track = match self.spotify.get_track(&parsed_track.track_id).await {
                Ok(t) => t,
                Err(err) => {
                    warn!(
                        track_id = %parsed_track.track_id,
                        error = %err,
                        "failed to fetch Spotify track metadata for direct submission"
                    );
                    report.failed_count += 1;
                    continue;
                }
            };

            let norm_key = normalize_title_artist(
                &track.title,
                &track.primary_artist,
                settings.dedup_sensitivity,
            );

            for target in &valid_targets {
                let pl_lock = self.lock_for_playlist(&target.target_playlist_id).await;
                let _guard = pl_lock.lock().await;

                match self
                    .stage_single_submission_inner(
                        &input,
                        parsed_track.raw_match.clone(),
                        parsed_track.canonical_url.clone(),
                        track.clone(),
                        &norm_key,
                        target.clone(),
                        None,
                        false,
                        &settings,
                        &templates,
                    )
                    .await?
                {
                    StageResult::SkippedIdempotent => {
                        report.skipped_idempotent += 1;
                    }
                    StageResult::PendingApproval { .. } => {
                        report.pending_count += 1;
                    }
                    StageResult::CleanStaged(history_id) => {
                        staged_adds.push(StagedCleanAdd {
                            history_id,
                            msg_index: 0,
                            target: target.clone(),
                            track: track.clone(),
                            canonical_url: parsed_track.canonical_url.clone(),
                            spotify_state: SpotifyAddState::Queued,
                            error_summary: None,
                        });
                    }
                }
            }
        }

        let _ = self.flush_staged_adds(&mut staged_adds).await?;
        for add in staged_adds {
            match add.spotify_state {
                SpotifyAddState::Synced => report.added_count += 1,
                _ => report.failed_count += 1,
            }
        }

        self.refresh_pending_badge().await;
        Ok(report)
    }

    /// Process an oldest-to-newest batch of `CATCHUP` messages, batching clean Spotify adds
    /// up to 100 URIs per playlist per flush.
    ///
    /// Returns the report and a per-input completion list (`Vec<String>` of processed message IDs
    /// in order) so the caller can advance `channel_sync_state` monotonically (numeric `u64`).
    pub async fn process_catchup_batch(
        &self,
        inputs: Vec<SubmissionInput>,
    ) -> Result<(CatchupBatchReport, Vec<String>), AppError> {
        let mut report = CatchupBatchReport::default();
        let mut completed_ids = Vec::with_capacity(inputs.len());
        if inputs.is_empty() {
            return Ok((report, completed_ids));
        }

        let settings = settings_repo::load_runtime_settings(&self.pool).await?;
        let templates = ReplyTemplates::load(&self.pool).await?;

        if settings.paused {
            return Ok((report, completed_ids));
        }

        let mut msg_buffers: Vec<MessageOutcomeBuffer> = Vec::with_capacity(inputs.len());
        let mut staged_adds: Vec<StagedCleanAdd> = Vec::new();
        let mut track_cache: HashMap<String, TrackMetadata> = HashMap::new();

        for input in inputs {
            report.messages_processed += 1;
            completed_ids.push(input.discord_message_id.clone());

            let msg_index = msg_buffers.len();
            let mut buf = MessageOutcomeBuffer {
                input: input.clone(),
                had_actionable_item: false,
                reply_ok_so_far: true,
                added_targets: Vec::new(),
                failed_targets: Vec::new(),
                pending_count_in_msg: 0,
            };

            if input.is_bot && settings.ignore_bot_messages {
                msg_buffers.push(buf);
                continue;
            }

            let content = expand_short_links(&input.content, settings.resolve_short_links).await;
        let parsed = parse_message(&content, settings.allow_multiple_links);
            if parsed.tracks.is_empty() {
                msg_buffers.push(buf);
                continue;
            }

            let rules =
                routing_repo::list_enabled_for_channel(&self.pool, &input.discord_channel_id)
                    .await?;
            let targets = match resolve_routes(&rules, parsed.prefix.as_deref()) {
                RouteOutcome::Matched(t) => t,
                RouteOutcome::NoPrefixMatch { attempted_prefix } => {
                    if settings.reply_to_submissions {
                        if let Some(prefix) = attempted_prefix {
                            let ctx = TemplateContext {
                                prefix,
                                date: short_date(&input.submitted_at),
                                ..TemplateContext::default()
                            };
                            let text = render_template(&templates.no_route_fallback, &ctx);
                            let _ = self
                                .messenger
                                .send_reply(
                                    &input.discord_channel_id,
                                    &input.discord_message_id,
                                    &text,
                                )
                                .await;
                        }
                    }
                    msg_buffers.push(buf);
                    continue;
                }
                RouteOutcome::NoRulesForChannel => {
                    msg_buffers.push(buf);
                    continue;
                }
            };

            for parsed_track in &parsed.tracks {
                let track = if let Some(cached) = track_cache.get(&parsed_track.track_id) {
                    cached.clone()
                } else {
                    match self.spotify.get_track(&parsed_track.track_id).await {
                        Ok(t) => {
                            track_cache.insert(parsed_track.track_id.clone(), t.clone());
                            t
                        }
                        Err(err) => {
                            warn!(
                                track_id = %parsed_track.track_id,
                                error = %err,
                                "failed to fetch Spotify track metadata during catch-up"
                            );
                            report.failed_count += 1;
                            buf.reply_ok_so_far = false;
                            continue;
                        }
                    }
                };

                let norm_key = normalize_title_artist(
                    &track.title,
                    &track.primary_artist,
                    settings.dedup_sensitivity,
                );

                for target in &targets {
                    let pl_lock = self.lock_for_playlist(&target.target_playlist_id).await;
                    let _guard = pl_lock.lock().await;

                    match self
                        .stage_single_submission(
                            &input,
                            parsed_track.raw_match.clone(),
                            parsed_track.canonical_url.clone(),
                            track.clone(),
                            &norm_key,
                            target.clone(),
                            &settings,
                            &templates,
                        )
                        .await?
                    {
                        StageResult::SkippedIdempotent => {}
                        StageResult::PendingApproval { prompt_sent } => {
                            buf.had_actionable_item = true;
                            buf.pending_count_in_msg += 1;
                            if !prompt_sent {
                                buf.reply_ok_so_far = false;
                            }
                            report.pending_count += 1;
                        }
                        StageResult::CleanStaged(history_id) => {
                            buf.had_actionable_item = true;
                            staged_adds.push(StagedCleanAdd {
                                history_id,
                                msg_index,
                                target: target.clone(),
                                track: track.clone(),
                                canonical_url: parsed_track.canonical_url.clone(),
                                spotify_state: SpotifyAddState::Queued,
                                error_summary: None,
                            });
                        }
                    }
                }
            }

            msg_buffers.push(buf);
        }

        // Flush all staged clean tracks grouped per target playlist (up to 100 URIs per request).
        report.spotify_batch_calls = self.flush_staged_adds(&mut staged_adds).await?;

        for add in staged_adds {
            let buf = &mut msg_buffers[add.msg_index];
            match add.spotify_state {
                SpotifyAddState::Synced => {
                    report.added_count += 1;
                    buf.added_targets
                        .push((add.target, add.track, add.canonical_url));
                }
                _ => {
                    report.failed_count += 1;
                    buf.reply_ok_so_far = false;
                    buf.failed_targets.push((
                        add.target,
                        add.track,
                        add.canonical_url,
                        add.error_summary
                            .unwrap_or_else(|| "Spotify add failed".to_string()),
                    ));
                }
            }
        }

        for buf in &mut msg_buffers {
            self.finalize_message_reply_and_delete(
                buf,
                settings.reply_to_submissions,
                settings.auto_delete_message,
                &templates,
            )
            .await;
        }

        self.refresh_pending_badge().await;
        Ok((report, completed_ids))
    }

    #[allow(clippy::too_many_arguments)]
    async fn stage_single_submission(
        &self,
        input: &SubmissionInput,
        raw_url: String,
        canonical_url: String,
        track: TrackMetadata,
        norm_key: &str,
        target: RouteTarget,
        settings: &settings_repo::RuntimeSettings,
        templates: &ReplyTemplates,
    ) -> Result<StageResult, AppError> {
        let rule_id = Some(target.rule_id);
        self.stage_single_submission_inner(
            input,
            raw_url,
            canonical_url,
            track,
            norm_key,
            target,
            rule_id,
            true,
            settings,
            templates,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn stage_single_submission_inner(
        &self,
        input: &SubmissionInput,
        raw_url: String,
        canonical_url: String,
        track: TrackMetadata,
        norm_key: &str,
        target: RouteTarget,
        matched_rule_id: Option<i64>,
        send_discord_prompt: bool,
        settings: &settings_repo::RuntimeSettings,
        templates: &ReplyTemplates,
    ) -> Result<StageResult, AppError> {
        let dup = check_duplicate(
            &self.pool,
            &target.target_playlist_id,
            &track,
            settings.dedup_sensitivity,
            settings.check_live_playlist_cache,
            settings.fuzzy_threshold,
        )
        .await?;

        if let Some(dup_match) = dup {
            let history_entry = NewTrackHistory {
                discord_message_id: input.discord_message_id.clone(),
                discord_channel_id: input.discord_channel_id.clone(),
                discord_guild_id: input.discord_guild_id.clone(),
                discord_user_id: input.discord_user_id.clone(),
                submitter_platform: input.submitter_platform,
                submitter_name: input.submitter_name.clone(),
                approved_by_name: None,
                raw_url,
                track_id: track.track_id.clone(),
                track_uri: track.track_uri.clone(),
                isrc: track.isrc.clone(),
                title: track.title.clone(),
                primary_artist: track.primary_artist.clone(),
                all_artists: track.all_artists.clone(),
                normalized_title_artist: norm_key.to_string(),
                album_name: track.album_name.clone(),
                duration_ms: track.duration_ms as i64,
                target_playlist_id: target.target_playlist_id.clone(),
                target_playlist_name: target.target_playlist_name.clone(),
                matched_rule_id,
                matched_prefix: target.matched_prefix.clone(),
                status: SubmissionStatus::PendingApproval,
                spotify_add_state: SpotifyAddState::NotAttempted,
                source: input.source,
                last_error: None,
                submitted_at: input.submitted_at.clone(),
                resolved_at: None,
            };

            let Some(history_id) = history_repo::insert_if_absent(&self.pool, &history_entry).await?
            else {
                return Ok(StageResult::SkippedIdempotent);
            };

            let approval_id = approval_repo::enqueue_pending(
                &self.pool,
                &NewApprovalEntry {
                    history_id,
                    target_playlist_id: target.target_playlist_id.clone(),
                    duplicate_reason: dup_match.reason,
                    matched_history_id: dup_match.matched_history_id,
                    matched_track_id: dup_match.matched_track_id,
                    matched_isrc: dup_match.matched_isrc,
                    matched_title: dup_match.matched_title.clone(),
                    matched_artist: dup_match.matched_artist.clone(),
                    similarity_score: Some(dup_match.similarity_score),
                },
            )
            .await?;

            let pending_count = approval_repo::count_pending(&self.pool).await.unwrap_or(1);
            let mut prompt_sent = true;

            if send_discord_prompt && settings.reply_to_submissions {
                let ctx = TemplateContext {
                    track_title: track.title.clone(),
                    artist: track.primary_artist.clone(),
                    all_artists: track.all_artists.join(", "),
                    album: track.album_name.clone(),
                    playlist_name: target.target_playlist_name.clone(),
                    playlist_list: target.target_playlist_name.clone(),
                    date: short_date(&input.submitted_at),
                    track_url: canonical_url,
                    matched_title: dup_match.matched_title,
                    matched_artist: dup_match.matched_artist,
                    duplicate_reason: dup_match.reason.human_label().to_string(),
                    prefix: target.matched_prefix.clone().unwrap_or_default(),
                    pending_count,
                    error_summary: String::new(),
                };
                let prompt_text = render_template(&templates.duplicate_flagged, &ctx);

                match self
                    .messenger
                    .send_approval_prompt(
                        &input.discord_channel_id,
                        &input.discord_message_id,
                        approval_id,
                        &prompt_text,
                    )
                    .await
                {
                    Ok(prompt_msg_id) => {
                        let _ = approval_repo::set_discord_prompt_message(
                            &self.pool,
                            approval_id,
                            &input.discord_channel_id,
                            &prompt_msg_id,
                        )
                        .await;
                    }
                    Err(err) => {
                        prompt_sent = false;
                        warn!(
                            approval_id,
                            error = %err,
                            "failed to post Discord approval buttons (item remains in local queue)"
                        );
                    }
                }
            }

            let _ = self
                .event_tx
                .send(WorkerEvent::HistoryRecorded { history_id });
            let _ = self
                .event_tx
                .send(WorkerEvent::ApprovalEnqueued { approval_id });

            return Ok(StageResult::PendingApproval { prompt_sent });
        }

        // Clean track — insert as ADDED/QUEUED immediately so subsequent tracks in the same
        // batch detect it as a duplicate before Spotify flushing occurs.
        let history_entry = NewTrackHistory {
            discord_message_id: input.discord_message_id.clone(),
            discord_channel_id: input.discord_channel_id.clone(),
            discord_guild_id: input.discord_guild_id.clone(),
            discord_user_id: input.discord_user_id.clone(),
            submitter_platform: input.submitter_platform,
            submitter_name: input.submitter_name.clone(),
            approved_by_name: None,
            raw_url,
            track_id: track.track_id,
            track_uri: track.track_uri,
            isrc: track.isrc,
            title: track.title,
            primary_artist: track.primary_artist,
            all_artists: track.all_artists,
            normalized_title_artist: norm_key.to_string(),
            album_name: track.album_name,
            duration_ms: track.duration_ms as i64,
            target_playlist_id: target.target_playlist_id,
            target_playlist_name: target.target_playlist_name,
            matched_rule_id,
            matched_prefix: target.matched_prefix,
            status: SubmissionStatus::Added,
            spotify_add_state: SpotifyAddState::Queued,
            source: input.source,
            last_error: None,
            submitted_at: input.submitted_at.clone(),
            resolved_at: Some(Utc::now().to_rfc3339()),
        };

        let Some(history_id) = history_repo::insert_if_absent(&self.pool, &history_entry).await?
        else {
            return Ok(StageResult::SkippedIdempotent);
        };

        let _ = self
            .event_tx
            .send(WorkerEvent::HistoryRecorded { history_id });

        Ok(StageResult::CleanStaged(history_id))
    }

    /// Flush staged clean tracks per target playlist in batches of up to 100 URIs.
    /// Returns total number of Spotify batch HTTP requests performed.
    async fn flush_staged_adds(&self, staged: &mut [StagedCleanAdd]) -> Result<usize, AppError> {
        let mut by_playlist: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (idx, item) in staged.iter().enumerate() {
            by_playlist
                .entry(item.target.target_playlist_id.clone())
                .or_default()
                .push(idx);
        }

        let mut total_calls = 0_usize;
        let now_iso = Utc::now().to_rfc3339();

        for (playlist_id, indices) in by_playlist {
            for chunk_indices in indices.chunks(MAX_ITEMS_BATCH_SIZE) {
                let uris: Vec<String> = chunk_indices
                    .iter()
                    .map(|&i| staged[i].track.track_uri.clone())
                    .collect();
                total_calls += 1;

                match self.spotify.add_playlist_items(&playlist_id, &uris).await {
                    Ok(_) => {
                        for &i in chunk_indices {
                            staged[i].spotify_state = SpotifyAddState::Synced;
                            staged[i].error_summary = None;
                            let history_id = staged[i].history_id;
                            history_repo::update_spotify_add_state(
                                &self.pool,
                                history_id,
                                SpotifyAddState::Synced,
                                None,
                            )
                            .await?;

                            // Keep playlist_items_cache warm for fast future dedup.
                            let norm_key = normalize_title_artist(
                                &staged[i].track.title,
                                &staged[i].track.primary_artist,
                                settings_repo::get_dedup_sensitivity(&self.pool).await?,
                            );
                            let _ = cache_repo::upsert_playlist_item(
                                &self.pool,
                                &staged[i].target.target_playlist_name,
                                &CachedPlaylistItem {
                                    playlist_id: playlist_id.clone(),
                                    track_id: staged[i].track.track_id.clone(),
                                    isrc: staged[i].track.isrc.clone(),
                                    title: staged[i].track.title.clone(),
                                    primary_artist: staged[i].track.primary_artist.clone(),
                                    normalized_title_artist: norm_key,
                                    added_at: Some(now_iso.clone()),
                                    synced_at: now_iso.clone(),
                                },
                            )
                            .await;
                        }
                    }
                    Err(err) => {
                        let summary = sanitize_error(&err.to_string());
                        warn!(playlist_id = %playlist_id, error = %summary, "Spotify batch add failed");
                        for &i in chunk_indices {
                            staged[i].spotify_state = SpotifyAddState::Failed;
                            staged[i].error_summary = Some(summary.clone());
                            history_repo::update_spotify_add_state(
                                &self.pool,
                                staged[i].history_id,
                                SpotifyAddState::Failed,
                                Some(&summary),
                            )
                            .await?;
                        }
                    }
                }
            }
        }

        Ok(total_calls)
    }

    async fn finalize_message_reply_and_delete(
        &self,
        buf: &mut MessageOutcomeBuffer,
        reply_enabled: bool,
        auto_delete: bool,
        templates: &ReplyTemplates,
    ) {
        if !buf.had_actionable_item {
            return;
        }

        if reply_enabled {
            let pending_count = approval_repo::count_pending(&self.pool).await.unwrap_or(0);
            let date = short_date(&buf.input.submitted_at);

            if !buf.added_targets.is_empty() {
                let text = if buf.added_targets.len() == 1 {
                    let (target, track, url) = &buf.added_targets[0];
                    render_template(
                        &templates.track_added,
                        &TemplateContext {
                            track_title: track.title.clone(),
                            artist: track.primary_artist.clone(),
                            all_artists: track.all_artists.join(", "),
                            album: track.album_name.clone(),
                            playlist_name: target.target_playlist_name.clone(),
                            playlist_list: target.target_playlist_name.clone(),
                            date: date.clone(),
                            track_url: url.clone(),
                            prefix: target.matched_prefix.clone().unwrap_or_default(),
                            pending_count,
                            ..TemplateContext::default()
                        },
                    )
                } else {
                    let (first_target, first_track, first_url) = &buf.added_targets[0];
                    let playlist_list = buf
                        .added_targets
                        .iter()
                        .map(|(t, _, _)| t.target_playlist_name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    render_template(
                        &templates.multi_playlist_summary,
                        &TemplateContext {
                            track_title: first_track.title.clone(),
                            artist: first_track.primary_artist.clone(),
                            all_artists: first_track.all_artists.join(", "),
                            album: first_track.album_name.clone(),
                            playlist_name: first_target.target_playlist_name.clone(),
                            playlist_list,
                            date: date.clone(),
                            track_url: first_url.clone(),
                            prefix: first_target.matched_prefix.clone().unwrap_or_default(),
                            pending_count,
                            ..TemplateContext::default()
                        },
                    )
                };

                if let Err(err) = self
                    .messenger
                    .send_reply(
                        &buf.input.discord_channel_id,
                        &buf.input.discord_message_id,
                        &text,
                    )
                    .await
                {
                    buf.reply_ok_so_far = false;
                    warn!(error = %err, "failed to send Discord confirmation reply");
                }
            }

            for (target, track, url, error_summary) in &buf.failed_targets {
                let text = render_template(
                    &templates.spotify_error,
                    &TemplateContext {
                        track_title: track.title.clone(),
                        artist: track.primary_artist.clone(),
                        all_artists: track.all_artists.join(", "),
                        album: track.album_name.clone(),
                        playlist_name: target.target_playlist_name.clone(),
                        playlist_list: target.target_playlist_name.clone(),
                        date: date.clone(),
                        track_url: url.clone(),
                        prefix: target.matched_prefix.clone().unwrap_or_default(),
                        pending_count,
                        error_summary: error_summary.clone(),
                        ..TemplateContext::default()
                    },
                );
                let _ = self
                    .messenger
                    .send_reply(
                        &buf.input.discord_channel_id,
                        &buf.input.discord_message_id,
                        &text,
                    )
                    .await;
            }
        }

        // Delete member's message ONLY after the reply/queue step succeeds.
        if auto_delete && buf.reply_ok_so_far {
            if let Err(err) = self
                .messenger
                .delete_message(
                    &buf.input.discord_channel_id,
                    &buf.input.discord_message_id,
                )
                .await
            {
                warn!(
                    channel_id = %buf.input.discord_channel_id,
                    message_id = %buf.input.discord_message_id,
                    error = %err,
                    "auto-delete failed (ensure bot has Manage Messages permission)"
                );
            }
        }
    }

    /// Resolve a pending duplicate approval atomically.
    ///
    /// Safe against simultaneous Discord button clicks and local Windows UI clicks.
    pub async fn resolve_approval(
        &self,
        approval_id: i64,
        approve: bool,
        resolved_by_type: ResolvedByType,
        resolved_by_discord_id: Option<&str>,
        note: Option<&str>,
    ) -> Result<ApprovalOutcome, AppError> {
        self.resolve_approval_named(
            approval_id,
            approve,
            resolved_by_type,
            resolved_by_discord_id,
            None,
            note,
        )
        .await
    }

    /// Resolve a pending duplicate approval atomically while recording the approver's display name locally.
    pub async fn resolve_approval_named(
        &self,
        approval_id: i64,
        approve: bool,
        resolved_by_type: ResolvedByType,
        resolved_by_discord_id: Option<&str>,
        resolved_by_name: Option<&str>,
        note: Option<&str>,
    ) -> Result<ApprovalOutcome, AppError> {
        let resolved = match approval_repo::resolve_approval_atomic_named(
            &self.pool,
            approval_id,
            approve,
            resolved_by_type,
            resolved_by_discord_id,
            resolved_by_name,
            note,
        )
        .await
        {
            Ok(r) => r,
            Err(DbError::AlreadyResolved(_)) => return Ok(ApprovalOutcome::AlreadyResolved),
            Err(other) => return Err(other.into()),
        };

        let templates = ReplyTemplates::load(&self.pool).await?;
        let history = history_repo::get_by_id(&self.pool, resolved.history_id).await?;
        let pending_count = approval_repo::count_pending(&self.pool).await.unwrap_or(0);

        let (title, artist, all_artists, album, playlist_name, track_url, date, track_id, isrc, norm_key) =
            match history {
                Some(h) => (
                    h.title,
                    h.primary_artist,
                    h.all_artists.join(", "),
                    h.album_name,
                    h.target_playlist_name,
                    format!("https://open.spotify.com/track/{}", h.track_id),
                    short_date(&h.submitted_at),
                    h.track_id,
                    h.isrc,
                    h.normalized_title_artist,
                ),
                None => (
                    "Track".to_string(),
                    "Artist".to_string(),
                    String::new(),
                    String::new(),
                    resolved.target_playlist_id.clone(),
                    String::new(),
                    String::new(),
                    String::new(),
                    None,
                    String::new(),
                ),
            };

        let outcome = if approve {
            let uris = vec![resolved.track_uri.clone()];
            match self
                .spotify
                .add_playlist_items(&resolved.target_playlist_id, &uris)
                .await
            {
                Ok(_) => {
                    history_repo::update_spotify_add_state(
                        &self.pool,
                        resolved.history_id,
                        SpotifyAddState::Synced,
                        None,
                    )
                    .await?;

                    if !track_id.is_empty() {
                        let now_iso = Utc::now().to_rfc3339();
                        let _ = cache_repo::upsert_playlist_item(
                            &self.pool,
                            &playlist_name,
                            &CachedPlaylistItem {
                                playlist_id: resolved.target_playlist_id.clone(),
                                track_id,
                                isrc,
                                title: title.clone(),
                                primary_artist: artist.clone(),
                                normalized_title_artist: norm_key,
                                added_at: Some(now_iso.clone()),
                                synced_at: now_iso,
                            },
                        )
                        .await;
                    }

                    let prompt_text = render_template(
                        &templates.duplicate_approved,
                        &TemplateContext {
                            track_title: title,
                            artist,
                            all_artists,
                            album,
                            playlist_name,
                            date,
                            track_url,
                            pending_count,
                            ..TemplateContext::default()
                        },
                    );
                    if let (Some(ch), Some(msg)) = (
                        resolved.discord_prompt_channel_id.as_deref(),
                        resolved.discord_prompt_message_id.as_deref(),
                    ) {
                        let _ = self
                            .messenger
                            .edit_approval_prompt_resolved(ch, msg, &prompt_text)
                            .await;
                    }
                    ApprovalOutcome::ApprovedSynced
                }
                Err(err) => {
                    let summary = sanitize_error(&err.to_string());
                    history_repo::update_spotify_add_state(
                        &self.pool,
                        resolved.history_id,
                        SpotifyAddState::Failed,
                        Some(&summary),
                    )
                    .await?;

                    let prompt_text = render_template(
                        &templates.spotify_error,
                        &TemplateContext {
                            track_title: title,
                            artist,
                            all_artists,
                            album,
                            playlist_name,
                            date,
                            track_url,
                            pending_count,
                            error_summary: summary.clone(),
                            ..TemplateContext::default()
                        },
                    );
                    if let (Some(ch), Some(msg)) = (
                        resolved.discord_prompt_channel_id.as_deref(),
                        resolved.discord_prompt_message_id.as_deref(),
                    ) {
                        let _ = self
                            .messenger
                            .edit_approval_prompt_resolved(ch, msg, &prompt_text)
                            .await;
                    }
                    ApprovalOutcome::ApprovedSpotifyFailed(summary)
                }
            }
        } else {
            let prompt_text = render_template(
                &templates.duplicate_rejected,
                &TemplateContext {
                    track_title: title,
                    artist,
                    all_artists,
                    album,
                    playlist_name,
                    date,
                    track_url,
                    pending_count,
                    ..TemplateContext::default()
                },
            );
            if let (Some(ch), Some(msg)) = (
                resolved.discord_prompt_channel_id.as_deref(),
                resolved.discord_prompt_message_id.as_deref(),
            ) {
                let _ = self
                    .messenger
                    .edit_approval_prompt_resolved(ch, msg, &prompt_text)
                    .await;
            }
            ApprovalOutcome::Rejected
        };

        let resolved_by = match resolved_by_type {
            ResolvedByType::LocalUi => "LOCAL_UI".to_string(),
            ResolvedByType::DiscordButton => "DISCORD_BUTTON".to_string(),
        };
        info!(approval_id, approve, resolved_by = %resolved_by, "approval queue item resolved");
        let _ = self.event_tx.send(WorkerEvent::ApprovalResolved {
            approval_id,
            approved: approve,
            resolved_by,
        });
        self.refresh_pending_badge().await;
        Ok(outcome)
    }

    /// Retry a `track_history` entry whose remote Spotify add previously failed.
    pub async fn retry_failed_history(&self, history_id: i64) -> Result<(), AppError> {
        let entry = history_repo::get_by_id(&self.pool, history_id)
            .await?
            .ok_or_else(|| DbError::NotFound(format!("track_history.id={history_id}")))?;

        history_repo::update_spotify_add_state(
            &self.pool,
            history_id,
            SpotifyAddState::Queued,
            None,
        )
        .await?;

        match self
            .spotify
            .add_playlist_items(&entry.target_playlist_id, std::slice::from_ref(&entry.track_uri))
            .await
        {
            Ok(_) => {
                history_repo::update_spotify_add_state(
                    &self.pool,
                    history_id,
                    SpotifyAddState::Synced,
                    None,
                )
                .await?;
                Ok(())
            }
            Err(err) => {
                let summary = sanitize_error(&err.to_string());
                history_repo::update_spotify_add_state(
                    &self.pool,
                    history_id,
                    SpotifyAddState::Failed,
                    Some(&summary),
                )
                .await?;
                Err(err.into())
            }
        }
    }

    async fn refresh_pending_badge(&self) {
        if let Ok(count) = approval_repo::count_pending(&self.pool).await {
            self.status_tx.send_modify(|s| {
                s.pending_approvals = count;
            });
        }
    }
}

enum StageResult {
    SkippedIdempotent,
    PendingApproval { prompt_sent: bool },
    CleanStaged(i64),
}

fn short_date(iso_timestamp: &str) -> String {
    iso_timestamp
        .split('T')
        .next()
        .unwrap_or(iso_timestamp)
        .to_string()
}

fn sanitize_error(raw: &str) -> String {
    raw.chars().take(180).collect()
}

/// Expand allowlisted `spotify.link/...` URLs into canonical `open.spotify.com/track/{id}` links.
/// Failures on individual short links are logged and skipped without aborting the message.
async fn expand_short_links(content: &str, enabled: bool) -> String {
    if !enabled {
        return content.to_string();
    }
    let short_links = extract_short_links(content);
    if short_links.is_empty() {
        return content.to_string();
    }

    let mut expanded = content.to_string();
    for short in short_links {
        match resolve_short_link(&short).await {
            Ok(canonical) => {
                debug!(short_url = %short, canonical = %canonical, "expanded spotify.link short URL");
                expanded.push(' ');
                expanded.push_str(&canonical);
            }
            Err(err) => {
                warn!(short_url = %short, error = %err, "ignored spotify.link URL (rejected or failed)");
            }
        }
    }
    expanded
}

#[allow(dead_code)]
fn _reason_check(_: DuplicateReason) {}
