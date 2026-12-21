use std::collections::HashSet;
use std::sync::Arc;

use serenity::builder::GetMessages;
use serenity::http::Http;
use serenity::model::id::{ChannelId, MessageId};
use sqlx::SqlitePool;
use tokio::sync::{mpsc, watch, Mutex, RwLock};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::db::{routing_repo, settings_repo, sync_repo};
use crate::pipeline::{PipelineProcessor, SubmissionInput};
use crate::types::{
    BootstrapPolicy, StatusSnapshot, SubmissionSource, SubmitterPlatform, WorkerEvent,
};

/// Result summary for a full catch-up sweep across all enabled channels.
#[derive(Debug, Clone, Default)]
pub struct CatchUpSummary {
    pub channels_checked: usize,
    pub messages_processed: usize,
    pub errors: usize,
}

/// Coordinates single-flight downtime catch-up using `GetMessages::after(last_id)`.
pub struct CatchUpCoordinator {
    pool: SqlitePool,
    http: Arc<RwLock<Option<Arc<Http>>>>,
    pipeline: Arc<PipelineProcessor>,
    event_tx: mpsc::UnboundedSender<WorkerEvent>,
    status_tx: watch::Sender<StatusSnapshot>,
    active_channels: Mutex<HashSet<String>>,
}

impl CatchUpCoordinator {
    pub fn new(
        pool: SqlitePool,
        http: Arc<RwLock<Option<Arc<Http>>>>,
        pipeline: Arc<PipelineProcessor>,
        event_tx: mpsc::UnboundedSender<WorkerEvent>,
        status_tx: watch::Sender<StatusSnapshot>,
    ) -> Self {
        Self {
            pool,
            http,
            pipeline,
            event_tx,
            status_tx,
            active_channels: Mutex::new(HashSet::new()),
        }
    }

    /// Sweep every enabled channel in `routing_rules` independently.
    pub async fn run_all_channels(&self, cancel: CancellationToken) -> CatchUpSummary {
        let mut summary = CatchUpSummary::default();

        let settings = match settings_repo::load_runtime_settings(&self.pool).await {
            Ok(s) => s,
            Err(err) => {
                warn!(error = %err, "failed to load runtime settings before catch-up");
                summary.errors += 1;
                return summary;
            }
        };
        if settings.paused {
            return summary;
        }

        let Some(http) = self.http.read().await.clone() else {
            return summary;
        };

        let channels = match routing_repo::list_enabled_channel_ids(&self.pool).await {
            Ok(c) => c,
            Err(err) => {
                warn!(error = %err, "failed to list enabled channels for catch-up");
                summary.errors += 1;
                return summary;
            }
        };

        for channel_id in channels {
            if cancel.is_cancelled() {
                break;
            }
            summary.channels_checked += 1;
            match self
                .catch_up_channel(
                    &http,
                    &channel_id,
                    settings.bootstrap_policy,
                    settings.bootstrap_backfill_limit,
                    &cancel,
                )
                .await
            {
                Ok(processed) => {
                    summary.messages_processed += processed;
                }
                Err(err) => {
                    summary.errors += 1;
                    warn!(channel_id = %channel_id, error = %err, "channel catch-up failed");
                    let _ = sync_repo::record_channel_error(&self.pool, &channel_id, &err).await;
                }
            }
        }

        self.status_tx.send_modify(|s| {
            s.active_catchup_channel = None;
        });

        let _ = self.event_tx.send(WorkerEvent::CatchUpCompleted {
            channels_checked: summary.channels_checked,
            messages_processed: summary.messages_processed,
            errors: summary.errors,
        });

        summary
    }

    async fn catch_up_channel(
        &self,
        http: &Http,
        channel_id_str: &str,
        bootstrap_policy: BootstrapPolicy,
        backfill_limit: u64,
        cancel: &CancellationToken,
    ) -> Result<usize, String> {
        // Single-flight guard per channel.
        {
            let mut active = self.active_channels.lock().await;
            if !active.insert(channel_id_str.to_string()) {
                return Ok(0);
            }
        }
        let _guard = ActiveChannelGuard {
            set: &self.active_channels,
            channel_id: channel_id_str.to_string(),
        };

        let ch_u64 = channel_id_str
            .trim()
            .parse::<u64>()
            .map_err(|_| format!("invalid Discord channel snowflake: {channel_id_str}"))?;
        let channel_id = ChannelId::new(ch_u64);

        self.status_tx.send_modify(|s| {
            s.active_catchup_channel = Some(channel_id_str.to_string());
        });

        let state = sync_repo::get_channel_state(&self.pool, channel_id_str)
            .await
            .map_err(|e| e.to_string())?;
        let cursor = state.and_then(|s| s.last_processed_message_id);

        // First launch bootstrap for a channel with no saved cursor.
        let Some(mut cursor_str) = cursor else {
            return self
                .bootstrap_channel(
                    http,
                    channel_id,
                    channel_id_str,
                    bootstrap_policy,
                    backfill_limit,
                )
                .await;
        };

        let mut total_processed = 0_usize;

        loop {
            if cancel.is_cancelled() {
                break;
            }
            let cursor_u64 = cursor_str
                .trim()
                .parse::<u64>()
                .map_err(|_| format!("invalid stored cursor snowflake: {cursor_str}"))?;

            let req = GetMessages::new()
                .after(MessageId::new(cursor_u64))
                .limit(100);
            let mut messages = channel_id
                .messages(http, req)
                .await
                .map_err(|e| e.to_string())?;

            if messages.is_empty() {
                break;
            }

            // Process strictly oldest-to-newest by numeric u64 snowflake ID.
            messages.sort_by_key(|m| m.id.get());
            let fetched_len = messages.len();
            let max_id = messages.last().map(|m| m.id.get()).unwrap_or(cursor_u64);

            let inputs: Vec<SubmissionInput> = messages
                .into_iter()
                .map(|m| {
                    let submitter_name = m
                        .author
                        .global_name
                        .clone()
                        .unwrap_or_else(|| m.author.name.clone());
                    SubmissionInput {
                        discord_message_id: m.id.to_string(),
                        discord_channel_id: channel_id_str.to_string(),
                        discord_guild_id: m.guild_id.map(|g| g.to_string()),
                        discord_channel_name: String::new(),
                        discord_user_id: m.author.id.to_string(),
                        submitter_platform: SubmitterPlatform::Discord,
                        submitter_name,
                        is_bot: m.author.bot,
                        content: m.content,
                        submitted_at: m
                            .timestamp
                            .to_rfc3339()
                            .unwrap_or_else(|| chrono::Utc::now().to_rfc3339()),
                        source: SubmissionSource::Catchup,
                    }
                })
                .collect();

            let (report, completed_ids) = self
                .pipeline
                .process_catchup_batch(inputs)
                .await
                .map_err(|e| e.to_string())?;

            // Advance cursor monotonically (numeric u64) only after each message completed the pipeline.
            for msg_id in completed_ids {
                sync_repo::advance_cursor(
                    &self.pool,
                    channel_id_str,
                    None,
                    "",
                    &msg_id,
                    false,
                )
                .await
                .map_err(|e| e.to_string())?;
            }

            total_processed += report.messages_processed;
            cursor_str = max_id.to_string();

            if fetched_len < 100 {
                break;
            }
        }

        sync_repo::mark_catchup_completed(&self.pool, channel_id_str)
            .await
            .map_err(|e| e.to_string())?;

        info!(
            channel_id = %channel_id_str,
            processed = total_processed,
            "channel catch-up completed"
        );
        Ok(total_processed)
    }

    async fn bootstrap_channel(
        &self,
        http: &Http,
        channel_id: ChannelId,
        channel_id_str: &str,
        policy: BootstrapPolicy,
        backfill_limit: u64,
    ) -> Result<usize, String> {
        match policy {
            BootstrapPolicy::StartFromNow => {
                // Record the latest message ID without ingesting historical chat messages.
                let latest = channel_id
                    .messages(http, GetMessages::new().limit(1))
                    .await
                    .map_err(|e| e.to_string())?;
                if let Some(msg) = latest.first() {
                    sync_repo::advance_cursor(
                        &self.pool,
                        channel_id_str,
                        msg.guild_id.map(|g| g.to_string()).as_deref(),
                        "",
                        &msg.id.to_string(),
                        false,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                }
                sync_repo::mark_catchup_completed(&self.pool, channel_id_str)
                    .await
                    .map_err(|e| e.to_string())?;
                info!(
                    channel_id = %channel_id_str,
                    "bootstrapped channel cursor with START_FROM_NOW policy"
                );
                Ok(0)
            }
            BootstrapPolicy::BackfillLastN => {
                let limit = backfill_limit.clamp(1, 100) as u8;
                let mut messages = channel_id
                    .messages(http, GetMessages::new().limit(limit))
                    .await
                    .map_err(|e| e.to_string())?;
                messages.sort_by_key(|m| m.id.get());

                let inputs: Vec<SubmissionInput> = messages
                    .into_iter()
                    .map(|m| {
                        let submitter_name = m
                            .author
                            .global_name
                            .clone()
                            .unwrap_or_else(|| m.author.name.clone());
                        SubmissionInput {
                            discord_message_id: m.id.to_string(),
                            discord_channel_id: channel_id_str.to_string(),
                            discord_guild_id: m.guild_id.map(|g| g.to_string()),
                            discord_channel_name: String::new(),
                            discord_user_id: m.author.id.to_string(),
                            submitter_platform: SubmitterPlatform::Discord,
                            submitter_name,
                            is_bot: m.author.bot,
                            content: m.content,
                            submitted_at: m
                                .timestamp
                                .to_rfc3339()
                                .unwrap_or_else(|| chrono::Utc::now().to_rfc3339()),
                            source: SubmissionSource::Catchup,
                        }
                    })
                    .collect();

                let (report, completed_ids) = self
                    .pipeline
                    .process_catchup_batch(inputs)
                    .await
                    .map_err(|e| e.to_string())?;

                for msg_id in completed_ids {
                    sync_repo::advance_cursor(
                        &self.pool,
                        channel_id_str,
                        None,
                        "",
                        &msg_id,
                        false,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                }

                sync_repo::mark_catchup_completed(&self.pool, channel_id_str)
                    .await
                    .map_err(|e| e.to_string())?;
                info!(
                    channel_id = %channel_id_str,
                    processed = report.messages_processed,
                    "bootstrapped channel with BACKFILL_LAST_N policy"
                );
                Ok(report.messages_processed)
            }
        }
    }
}

struct ActiveChannelGuard<'a> {
    set: &'a Mutex<HashSet<String>>,
    channel_id: String,
}

impl Drop for ActiveChannelGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.set.try_lock() {
            guard.remove(&self.channel_id);
        }
    }
}
