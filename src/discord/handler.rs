use std::sync::Arc;

use serenity::async_trait;
use serenity::builder::{CreateInteractionResponse, CreateInteractionResponseMessage};
use serenity::http::Http;
use serenity::model::application::Interaction;
use serenity::model::channel::Message;
use serenity::model::gateway::Ready;
use serenity::prelude::{Context, EventHandler};
use sqlx::SqlitePool;
use tokio::sync::{watch, RwLock};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::config::{render_template, ReplyTemplates, TemplateContext};
use crate::db::{routing_repo, settings_repo, sync_repo};
use crate::discord::actions::{is_authorized_approver_extended, parse_approval_custom_id};
use crate::discord::catchup::CatchUpCoordinator;
use crate::pipeline::{ApprovalOutcome, PipelineProcessor, SubmissionInput};
use crate::types::{
    DiscordConnectionState, ResolvedByType, StatusSnapshot, SubmissionSource, SubmitterPlatform,
};

/// Live Serenity `0.12` event handler wired into the unified pipeline and catch-up engine.
pub struct BotEventHandler {
    pool: SqlitePool,
    http_slot: Arc<RwLock<Option<Arc<Http>>>>,
    pipeline: Arc<PipelineProcessor>,
    catchup: Arc<CatchUpCoordinator>,
    status_tx: watch::Sender<StatusSnapshot>,
    cancel: CancellationToken,
}

impl BotEventHandler {
    pub fn new(
        pool: SqlitePool,
        http_slot: Arc<RwLock<Option<Arc<Http>>>>,
        pipeline: Arc<PipelineProcessor>,
        catchup: Arc<CatchUpCoordinator>,
        status_tx: watch::Sender<StatusSnapshot>,
        cancel: CancellationToken,
    ) -> Self {
        Self {
            pool,
            http_slot,
            pipeline,
            catchup,
            status_tx,
            cancel,
        }
    }
}

#[async_trait]
impl EventHandler for BotEventHandler {
    async fn ready(&self, ctx: Context, ready: Ready) {
        let bot_name = ready.user.name.clone();
        info!(bot_username = %bot_name, guilds = ready.guilds.len(), "Discord gateway connected");

        // Publish active Http handle for catch-up and UI-driven approval edits.
        *self.http_slot.write().await = Some(ctx.http.clone());

        self.status_tx.send_modify(|s| {
            s.discord = DiscordConnectionState::Connected {
                bot_username: bot_name.clone(),
            };
        });

        // Trigger automatic downtime catch-up on startup/reconnect if enabled.
        let run_catchup = settings_repo::load_runtime_settings(&self.pool)
            .await
            .map(|s| s.catchup_enabled_on_startup && !s.paused)
            .unwrap_or(false);

        if run_catchup {
            let catchup = self.catchup.clone();
            let cancel = self.cancel.clone();
            tokio::spawn(async move {
                catchup.run_all_channels(cancel).await;
            });
        }
    }

    async fn message(&self, _ctx: Context, msg: Message) {
        // Ignore DMs (no guild_id) and unrouted channels without touching Spotify.
        if msg.guild_id.is_none() {
            return;
        }
        let channel_id_str = msg.channel_id.to_string();
        let has_rules = match routing_repo::list_enabled_for_channel(&self.pool, &channel_id_str).await {
            Ok(rules) => !rules.is_empty(),
            Err(err) => {
                warn!(channel_id = %channel_id_str, error = %err, "failed to load channel routing rules");
                return;
            }
        };
        if !has_rules {
            return;
        }

        let submitter_name = msg
            .author
            .global_name
            .clone()
            .unwrap_or_else(|| msg.author.name.clone());

        let input = SubmissionInput {
            discord_message_id: msg.id.to_string(),
            discord_channel_id: channel_id_str.clone(),
            discord_guild_id: msg.guild_id.map(|g| g.to_string()),
            discord_channel_name: String::new(),
            discord_user_id: msg.author.id.to_string(),
            submitter_platform: SubmitterPlatform::Discord,
            submitter_name,
            is_bot: msg.author.bot,
            content: msg.content,
            submitted_at: msg
                .timestamp
                .to_rfc3339()
                .unwrap_or_else(|| chrono::Utc::now().to_rfc3339()),
            source: SubmissionSource::Live,
        };

        let msg_id_str = input.discord_message_id.clone();
        let guild_id_str = input.discord_guild_id.clone();

        match self.pipeline.process_message(input).await {
            Ok(_) => {
                let _ = sync_repo::advance_cursor(
                    &self.pool,
                    &channel_id_str,
                    guild_id_str.as_deref(),
                    "",
                    &msg_id_str,
                    true,
                )
                .await;
            }
            Err(err) => {
                warn!(
                    channel_id = %channel_id_str,
                    message_id = %msg_id_str,
                    error = %err,
                    "live message pipeline failed"
                );
            }
        }
    }

    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        let Interaction::Component(component) = interaction else {
            return;
        };
        let Some((approval_id, approve)) = parse_approval_custom_id(&component.data.custom_id) else {
            return;
        };

        let user_id = component.user.id.to_string();
        let settings = match settings_repo::load_runtime_settings(&self.pool).await {
            Ok(s) => s,
            Err(err) => {
                warn!(error = %err, "failed to load runtime settings for button auth check");
                return;
            }
        };
        let templates = ReplyTemplates::load(&self.pool).await.unwrap_or_default();

        let member_role_ids: Vec<String> = component
            .member
            .as_ref()
            .map(|m| m.roles.iter().map(|r| r.to_string()).collect())
            .unwrap_or_default();
        let is_guild_admin = component
            .member
            .as_ref()
            .and_then(|m| m.permissions)
            .is_some_and(|p| p.administrator() || p.manage_guild());

        // Enforce authorization: explicit IDs, Server Admins, Role IDs, or optional usernames.
        if !is_authorized_approver_extended(
            &user_id,
            &component.user.name,
            component.user.global_name.as_deref(),
            &member_role_ids,
            is_guild_admin,
            &settings.approver_user_ids,
            &settings.approver_usernames,
            &settings.approver_role_ids,
            settings.allow_server_admins,
        ) {
            let reply = render_template(&templates.unauthorized_button, &TemplateContext::default());
            let _ = component
                .create_response(
                    &ctx.http,
                    CreateInteractionResponse::Message(
                        CreateInteractionResponseMessage::new()
                            .content(reply)
                            .ephemeral(true),
                    ),
                )
                .await;
            return;
        }

        let approver_name = component
            .user
            .global_name
            .clone()
            .unwrap_or_else(|| component.user.name.clone());
        let ephemeral_feedback = settings.approver_only_feedback;

        // Acknowledge immediately so Discord never times out the 3-second interaction window.
        let _ = component
            .create_response(
                &ctx.http,
                CreateInteractionResponse::Defer(
                    CreateInteractionResponseMessage::new().ephemeral(ephemeral_feedback),
                ),
            )
            .await;

        let outcome = self
            .pipeline
            .resolve_approval_named(
                approval_id,
                approve,
                ResolvedByType::DiscordButton,
                Some(&user_id),
                Some(&approver_name),
                None,
            )
            .await;

        let followup_text = match outcome {
            Ok(ApprovalOutcome::ApprovedSynced) if !ephemeral_feedback => {
                format!("Approved and added to Spotify by **{approver_name}**.")
            }
            Ok(ApprovalOutcome::ApprovedSynced) => "Approved and added to Spotify.".to_string(),
            Ok(ApprovalOutcome::ApprovedSpotifyFailed(_)) if !ephemeral_feedback => format!(
                "Approved by **{approver_name}**, but Spotify add failed (saved locally for retry)."
            ),
            Ok(ApprovalOutcome::ApprovedSpotifyFailed(_)) => {
                "Approved, but Spotify add failed (saved locally for retry).".to_string()
            }
            Ok(ApprovalOutcome::Rejected) if !ephemeral_feedback => {
                format!("Rejected duplicate submission by **{approver_name}**.")
            }
            Ok(ApprovalOutcome::Rejected) => "Rejected duplicate submission.".to_string(),
            Ok(ApprovalOutcome::AlreadyResolved) => {
                "This item was already resolved (no duplicate action taken).".to_string()
            }
            Err(_) => "Could not process approval right now. Check desktop logs.".to_string(),
        };

        let _ = component
            .create_followup(
                &ctx.http,
                serenity::builder::CreateInteractionResponseFollowup::new()
                    .content(followup_text)
                    .ephemeral(ephemeral_feedback),
            )
            .await;
    }
}
