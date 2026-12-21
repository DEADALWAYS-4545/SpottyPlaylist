use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::sync::watch;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::pipeline::{PipelineProcessor, SubmissionInput};
use crate::twitch::auth::TwitchTokenManager;
use crate::types::{
    PlaylistTarget, StatusSnapshot, SubmissionSource, SubmitterPlatform, TwitchConnectionState,
    TwitchRewardRule,
};

const TWITCH_EVENTSUB_WS_URL: &str = "wss://eventsub.wss.twitch.tv/ws";
const REDEMPTION_SUB_TYPE: &str = "channel.channel_points_custom_reward_redemption.add";

/// Parsed Twitch Channel Points custom reward redemption payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwitchRedemptionEvent {
    pub redemption_id: String,
    pub reward_id: String,
    pub reward_title: String,
    pub user_id: String,
    pub user_login: String,
    pub user_name: String,
    pub user_input: String,
    pub redeemed_at: String,
}

/// Relevant EventSub WebSocket frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventSubMessage {
    Welcome { session_id: String },
    Keepalive,
    Reconnect { reconnect_url: String },
    Redemption(TwitchRedemptionEvent),
    Revocation { reason: String },
    Other,
}

/// Runtime configuration for the Twitch EventSub Channel Points worker.
#[derive(Debug, Clone)]
pub struct EventSubWorkerConfig {
    pub broadcaster_id: String,
    pub channel_login: String,
    pub reward_rules: Vec<TwitchRewardRule>,
    pub auto_update_redemption: bool,
}

/// Collect unique target playlists across all enabled reward rules matching `event`.
pub fn matched_reward_playlists(
    event: &TwitchRedemptionEvent,
    rules: &[TwitchRewardRule],
) -> Vec<PlaylistTarget> {
    let mut out: Vec<PlaylistTarget> = Vec::new();
    for rule in rules {
        if !rule.enabled || rule.playlists.is_empty() {
            continue;
        }
        if !reward_matches_filter(event, &rule.reward_filter) {
            continue;
        }
        for pl in &rule.playlists {
            if !pl.playlist_id.trim().is_empty()
                && !out.iter().any(|existing| existing.playlist_id == pl.playlist_id)
            {
                out.push(pl.clone());
            }
        }
    }
    out
}

/// Parse a raw Twitch EventSub WebSocket JSON message.
pub fn parse_eventsub_message(raw_json: &str) -> Result<EventSubMessage, String> {
    let v: Value =
        serde_json::from_str(raw_json).map_err(|e| format!("Invalid EventSub JSON: {e}"))?;
    let msg_type = v
        .pointer("/metadata/message_type")
        .and_then(Value::as_str)
        .unwrap_or("");

    match msg_type {
        "session_welcome" => {
            let session_id = v
                .pointer("/payload/session/id")
                .and_then(Value::as_str)
                .ok_or_else(|| "EventSub welcome missing session.id".to_string())?;
            Ok(EventSubMessage::Welcome {
                session_id: session_id.to_string(),
            })
        }
        "session_keepalive" => Ok(EventSubMessage::Keepalive),
        "session_reconnect" => {
            let url = v
                .pointer("/payload/session/reconnect_url")
                .and_then(Value::as_str)
                .ok_or_else(|| "EventSub reconnect missing reconnect_url".to_string())?;
            Ok(EventSubMessage::Reconnect {
                reconnect_url: url.to_string(),
            })
        }
        "revocation" => {
            let reason = v
                .pointer("/payload/subscription/status")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string();
            Ok(EventSubMessage::Revocation { reason })
        }
        "notification" => {
            let sub_type = v
                .pointer("/metadata/subscription_type")
                .and_then(Value::as_str)
                .unwrap_or("");
            if sub_type != REDEMPTION_SUB_TYPE {
                return Ok(EventSubMessage::Other);
            }
            let event = v
                .pointer("/payload/event")
                .ok_or_else(|| "EventSub notification missing payload.event".to_string())?;

            let get_str = |ptr: &str| {
                event
                    .pointer(ptr)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            };

            Ok(EventSubMessage::Redemption(TwitchRedemptionEvent {
                redemption_id: get_str("/id"),
                reward_id: get_str("/reward/id"),
                reward_title: get_str("/reward/title"),
                user_id: get_str("/user_id"),
                user_login: get_str("/user_login"),
                user_name: {
                    let display = get_str("/user_name");
                    if display.is_empty() {
                        get_str("/user_login")
                    } else {
                        display
                    }
                },
                user_input: get_str("/user_input"),
                redeemed_at: {
                    let ts = get_str("/redeemed_at");
                    if ts.is_empty() {
                        chrono::Utc::now().to_rfc3339()
                    } else {
                        ts
                    }
                },
            }))
        }
        _ => Ok(EventSubMessage::Other),
    }
}

/// Match a reward redemption against an optional user-configured filter.
/// Empty filter matches all custom rewards; otherwise matches exact reward ID
/// or case-insensitive reward title.
pub fn reward_matches_filter(event: &TwitchRedemptionEvent, filter: &str) -> bool {
    let trimmed = filter.trim();
    if trimmed.is_empty() {
        return true;
    }
    event.reward_id == trimmed || event.reward_title.eq_ignore_ascii_case(trimmed)
}

async fn subscribe_redemptions(
    auth: &TwitchTokenManager,
    broadcaster_id: &str,
    session_id: &str,
) -> Result<(), String> {
    let token = auth.get_access_token(false).await?;
    let body = serde_json::json!({
        "type": REDEMPTION_SUB_TYPE,
        "version": "1",
        "condition": {
            "broadcaster_user_id": broadcaster_id
        },
        "transport": {
            "method": "websocket",
            "session_id": session_id
        }
    });

    let resp = auth
        .http()
        .post(&auth.endpoints().eventsub_url)
        .header("Client-Id", auth.client_id())
        .bearer_auth(&token)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("EventSub subscribe request failed: {e}"))?;

    if !resp.status().is_success() {
        let code = resp.status();
        let text = resp.text().await.unwrap_or_default();
        let snippet: String = text.chars().take(220).collect();
        if code == reqwest::StatusCode::FORBIDDEN {
            return Err(format!(
                "EventSub denied (HTTP 403) — Channel Points require a Twitch Affiliate/Partner account or re-signing in. Details: {snippet}"
            ));
        }
        return Err(format!("EventSub subscribe failed (HTTP {code}): {snippet}"));
    }
    Ok(())
}

/// Run the Twitch EventSub WebSocket listener for Channel Points redemptions.
pub async fn run_eventsub_worker(
    auth: Arc<TwitchTokenManager>,
    pipeline: Arc<PipelineProcessor>,
    status_tx: watch::Sender<StatusSnapshot>,
    config: EventSubWorkerConfig,
    cancel: CancellationToken,
) {
    let mut ws_url = TWITCH_EVENTSUB_WS_URL.to_string();
    let mut backoff_secs = 2_u64;

    loop {
        if cancel.is_cancelled() {
            break;
        }

        let conn = tokio::select! {
            _ = cancel.cancelled() => break,
            res = connect_async(&ws_url) => res,
        };

        let (mut ws, _) = match conn {
            Ok(pair) => pair,
            Err(err) => {
                warn!(error = %err, "Twitch EventSub WebSocket connect failed");
                status_tx.send_modify(|s| {
                    s.twitch =
                        TwitchConnectionState::AuthError(format!("EventSub connect failed: {err}"));
                });
                ws_url = TWITCH_EVENTSUB_WS_URL.to_string();
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                }
                backoff_secs = (backoff_secs * 2).min(60);
                continue;
            }
        };

        backoff_secs = 2;
        let mut should_reconnect_custom = false;

        while !cancel.is_cancelled() {
            let next = tokio::select! {
                _ = cancel.cancelled() => {
                    let _ = ws.close(None).await;
                    return;
                }
                item = ws.next() => item,
            };

            let Some(Ok(frame)) = next else {
                warn!("Twitch EventSub connection closed; reconnecting");
                break;
            };

            match frame {
                Message::Text(text) => {
                    let parsed = match parse_eventsub_message(&text) {
                        Ok(m) => m,
                        Err(err) => {
                            warn!(error = %err, "ignored malformed EventSub message");
                            continue;
                        }
                    };

                    match parsed {
                        EventSubMessage::Welcome { session_id } => {
                            if let Err(err) =
                                subscribe_redemptions(&auth, &config.broadcaster_id, &session_id)
                                    .await
                            {
                                warn!(error = %err, "Twitch EventSub subscription failed");
                                status_tx.send_modify(|s| {
                                    s.twitch = TwitchConnectionState::AuthError(err);
                                });
                                break;
                            }
                            info!(
                                channel = %config.channel_login,
                                rules = config.reward_rules.len(),
                                "Twitch EventSub Channel Points subscribed"
                            );
                            status_tx.send_modify(|s| {
                                s.twitch = TwitchConnectionState::Connected {
                                    channel_login: config.channel_login.clone(),
                                };
                            });
                        }
                        EventSubMessage::Reconnect { reconnect_url } => {
                            info!("Twitch EventSub requested reconnect");
                            ws_url = reconnect_url;
                            should_reconnect_custom = true;
                            break;
                        }
                        EventSubMessage::Revocation { reason } => {
                            warn!(reason = %reason, "Twitch EventSub subscription revoked");
                            status_tx.send_modify(|s| {
                                s.twitch = TwitchConnectionState::AuthError(format!(
                                    "EventSub revoked: {reason}"
                                ));
                            });
                            break;
                        }
                        EventSubMessage::Redemption(event) => {
                            let target_playlists =
                                matched_reward_playlists(&event, &config.reward_rules);
                            if target_playlists.is_empty() {
                                continue;
                            }
                            let input = SubmissionInput {
                                discord_message_id: format!("twitch-pts-{}", event.redemption_id),
                                discord_channel_id: format!("twitch:{}", config.channel_login),
                                discord_guild_id: None,
                                discord_channel_name: format!("Points: {}", event.reward_title),
                                discord_user_id: format!("twitch:{}", event.user_id),
                                submitter_platform: SubmitterPlatform::TwitchChannelPoints,
                                submitter_name: event.user_name.clone(),
                                is_bot: false,
                                content: event.user_input.clone(),
                                submitted_at: event.redeemed_at.clone(),
                                source: SubmissionSource::Live,
                            };

                            let new_status = match pipeline
                                .process_direct_targets(input, &target_playlists)
                                .await
                            {
                                Ok(report) if report.added_count > 0 => Some("FULFILLED"),
                                Ok(report) if report.pending_count > 0 => None,
                                Ok(_) => Some("CANCELED"),
                                Err(err) => {
                                    warn!(error = %err, "Twitch Channel Points pipeline failed");
                                    None
                                }
                            };

                            if config.auto_update_redemption {
                                if let Some(status) = new_status {
                                    if let Err(err) = auth
                                        .update_redemption_status(
                                            &config.broadcaster_id,
                                            &event.reward_id,
                                            &event.redemption_id,
                                            status,
                                        )
                                        .await
                                    {
                                        warn!(
                                            error = %err,
                                            redemption_id = %event.redemption_id,
                                            "failed to update Twitch redemption status"
                                        );
                                    }
                                }
                            }
                        }
                        EventSubMessage::Keepalive | EventSubMessage::Other => {}
                    }
                }
                Message::Ping(data) => {
                    let _ = ws.send(Message::Pong(data)).await;
                }
                Message::Close(_) => break,
                _ => {}
            }
        }

        if !should_reconnect_custom {
            ws_url = TWITCH_EVENTSUB_WS_URL.to_string();
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
            }
        }
    }
}
