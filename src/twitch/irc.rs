use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::sync::watch;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::pipeline::{PipelineProcessor, SubmissionInput};
use crate::twitch::auth::TwitchTokenManager;
use crate::types::{
    PlaylistTarget, StatusSnapshot, SubmissionSource, SubmitterPlatform, TwitchCommandRule,
    TwitchConnectionState, TwitchRolePolicy,
};

const TWITCH_IRC_WS_URL: &str = "wss://irc-ws.chat.twitch.tv:443";

/// Parsed Twitch IRCv3 `PRIVMSG` line with user roles and display name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwitchChatMessage {
    pub id: String,
    pub user_id: String,
    pub login: String,
    pub display_name: String,
    pub text: String,
    pub is_broadcaster: bool,
    pub is_mod: bool,
    pub is_vip: bool,
    pub is_sub: bool,
}

/// Runtime configuration for the Twitch IRC chat command listener.
#[derive(Debug, Clone)]
pub struct IrcWorkerConfig {
    pub channel_login: String,
    pub bot_login: String,
    pub command_rules: Vec<TwitchCommandRule>,
    pub reply_in_chat: bool,
}

/// Match a chat message against all enabled command rules (prefix + role policy).
/// Returns `(combined_args, deduplicated_target_playlists)`.
pub fn match_command_rules(
    msg: &TwitchChatMessage,
    rules: &[TwitchCommandRule],
) -> Option<(String, Vec<PlaylistTarget>)> {
    let mut matched_args: Option<String> = None;
    let mut targets: Vec<PlaylistTarget> = Vec::new();
    for rule in rules {
        if !rule.enabled || rule.playlists.is_empty() {
            continue;
        }
        let Some(args) = matches_chat_command(&msg.text, &rule.command) else {
            continue;
        };
        if args.is_empty() || !role_allowed(msg, rule.role_policy) {
            continue;
        }
        if matched_args.is_none() {
            matched_args = Some(args);
        }
        for pl in &rule.playlists {
            if !pl.playlist_id.trim().is_empty()
                && !targets.iter().any(|existing| existing.playlist_id == pl.playlist_id)
            {
                targets.push(pl.clone());
            }
        }
    }
    matched_args.filter(|_| !targets.is_empty()).map(|a| (a, targets))
}

/// Parse an IRCv3 `PRIVMSG` line (with tags) into a [`TwitchChatMessage`].
pub fn parse_irc_privmsg(raw_line: &str) -> Option<TwitchChatMessage> {
    let line = raw_line.trim_end_matches(['\r', '\n']);
    let (tags, rest) = if let Some(stripped) = line.strip_prefix('@') {
        let (tag_str, after) = stripped.split_once(' ')?;
        (parse_tags(tag_str), after)
    } else {
        (HashMap::new(), line)
    };

    let (prefix, after_prefix) = rest.strip_prefix(':')?.split_once(' ')?;
    let (cmd_and_channel, text) = after_prefix.split_once(" :")?;
    if !cmd_and_channel.starts_with("PRIVMSG ") {
        return None;
    }

    let login = prefix
        .split_once('!')
        .map(|(u, _)| u.to_string())
        .unwrap_or_default();

    let display_name = tags
        .get("display-name")
        .filter(|v| !v.is_empty())
        .cloned()
        .unwrap_or_else(|| login.clone());

    let badges = tags.get("badges").map(String::as_str).unwrap_or("");
    let is_broadcaster = badges.split(',').any(|b| b.starts_with("broadcaster/"));
    let is_mod = is_broadcaster
        || tags.get("mod").map(String::as_str) == Some("1")
        || badges.split(',').any(|b| b.starts_with("moderator/"));
    let is_vip = tags.get("vip").map(String::as_str) == Some("1")
        || badges.split(',').any(|b| b.starts_with("vip/"));
    let is_sub = tags.get("subscriber").map(String::as_str) == Some("1")
        || badges.split(',').any(|b| b.starts_with("subscriber/"))
        || badges.split(',').any(|b| b.starts_with("founder/"));

    let id = tags
        .get("id")
        .filter(|v| !v.is_empty())
        .cloned()
        .unwrap_or_else(|| chrono::Utc::now().timestamp_millis().to_string());
    let user_id = tags.get("user-id").cloned().unwrap_or_default();

    Some(TwitchChatMessage {
        id,
        user_id,
        login,
        display_name,
        text: text.to_string(),
        is_broadcaster,
        is_mod,
        is_vip,
        is_sub,
    })
}

fn parse_tags(tag_str: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in tag_str.split(';') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(k.to_string(), unescape_irc_tag(v));
        }
    }
    map
}

fn unescape_irc_tag(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some(':') => out.push(';'),
                Some('s') => out.push(' '),
                Some('\\') => out.push('\\'),
                Some('r') => out.push('\r'),
                Some('n') => out.push('\n'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Check if a chat message starts with the configured command (case-insensitive)
/// and return the trailing argument string if matched.
pub fn matches_chat_command(text: &str, command: &str) -> Option<String> {
    let cmd = command.trim();
    if cmd.is_empty() {
        return None;
    }
    let trimmed = text.trim();
    let lower_text = trimmed.to_ascii_lowercase();
    let lower_cmd = cmd.to_ascii_lowercase();

    if !lower_text.starts_with(&lower_cmd) {
        return None;
    }
    let after = &trimmed[cmd.len()..];
    if after.is_empty() {
        return Some(String::new());
    }
    let first = after.chars().next()?;
    if !first.is_whitespace() {
        return None;
    }
    Some(after.trim().to_string())
}

/// Enforce the configured Twitch chat role requirement for song requests.
pub fn role_allowed(msg: &TwitchChatMessage, policy: TwitchRolePolicy) -> bool {
    match policy {
        TwitchRolePolicy::Everyone => true,
        TwitchRolePolicy::Subscribers => {
            msg.is_broadcaster || msg.is_mod || msg.is_vip || msg.is_sub
        }
        TwitchRolePolicy::Vips => msg.is_broadcaster || msg.is_mod || msg.is_vip,
        TwitchRolePolicy::Moderators => msg.is_broadcaster || msg.is_mod,
        TwitchRolePolicy::Broadcaster => msg.is_broadcaster,
    }
}

/// Run the Twitch IRC chat command listener until `cancel` is triggered.
pub async fn run_irc_worker(
    auth: Arc<TwitchTokenManager>,
    pipeline: Arc<PipelineProcessor>,
    status_tx: watch::Sender<StatusSnapshot>,
    config: IrcWorkerConfig,
    cancel: CancellationToken,
) {
    let channel = config.channel_login.trim().trim_start_matches('#').to_lowercase();
    let bot_login = config.bot_login.trim().to_lowercase();
    if channel.is_empty() || bot_login.is_empty() {
        warn!("Twitch IRC worker skipped: missing channel or bot login");
        return;
    }

    let mut backoff_secs = 2_u64;

    loop {
        if cancel.is_cancelled() {
            break;
        }

        let token = match auth.get_access_token(false).await {
            Ok(t) => t,
            Err(err) => {
                warn!(error = %err, "Twitch IRC auth failed");
                status_tx.send_modify(|s| s.twitch = TwitchConnectionState::AuthError(err));
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                }
                backoff_secs = (backoff_secs * 2).min(60);
                continue;
            }
        };

        let conn = tokio::select! {
            _ = cancel.cancelled() => break,
            res = connect_async(TWITCH_IRC_WS_URL) => res,
        };

        let (mut ws, _) = match conn {
            Ok(pair) => pair,
            Err(err) => {
                warn!(error = %err, "Twitch IRC WebSocket connect failed");
                status_tx.send_modify(|s| {
                    s.twitch = TwitchConnectionState::AuthError(format!("IRC connect failed: {err}"));
                });
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                }
                backoff_secs = (backoff_secs * 2).min(60);
                continue;
            }
        };

        let setup_cmds = [
            "CAP REQ :twitch.tv/tags twitch.tv/commands".to_string(),
            format!("PASS oauth:{token}"),
            format!("NICK {bot_login}"),
            format!("JOIN #{channel}"),
        ];
        let mut setup_ok = true;
        for cmd in setup_cmds {
            if let Err(err) = ws.send(Message::Text(cmd)).await {
                warn!(error = %err, "Twitch IRC handshake send failed");
                setup_ok = false;
                break;
            }
        }
        if !setup_ok {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
            }
            backoff_secs = (backoff_secs * 2).min(60);
            continue;
        }

        backoff_secs = 2;
        info!(channel = %channel, rules = config.command_rules.len(), "Twitch IRC chat command listener connected");
        status_tx.send_modify(|s| {
            s.twitch = TwitchConnectionState::Connected {
                channel_login: channel.clone(),
            };
        });

        while !cancel.is_cancelled() {
            let next = tokio::select! {
                _ = cancel.cancelled() => {
                    let _ = ws.close(None).await;
                    return;
                }
                item = ws.next() => item,
            };

            let Some(Ok(frame)) = next else {
                warn!("Twitch IRC connection closed; reconnecting");
                break;
            };

            match frame {
                Message::Text(text) => {
                    for line in text.split("\r\n") {
                        if line.is_empty() {
                            continue;
                        }
                        if let Some(pong_target) = line.strip_prefix("PING ") {
                            let _ = ws
                                .send(Message::Text(format!("PONG {pong_target}")))
                                .await;
                            continue;
                        }
                        if line.contains("Login authentication failed") {
                            warn!("Twitch IRC login failed; forcing token refresh on reconnect");
                            let _ = auth.get_access_token(true).await;
                            break;
                        }

                        let Some(msg) = parse_irc_privmsg(line) else {
                            continue;
                        };
                        let Some((args, target_playlists)) =
                            match_command_rules(&msg, &config.command_rules)
                        else {
                            continue;
                        };

                        let input = SubmissionInput {
                            discord_message_id: format!("twitch-chat-{}", msg.id),
                            discord_channel_id: format!("twitch:{channel}"),
                            discord_guild_id: None,
                            discord_channel_name: format!("#{channel}"),
                            discord_user_id: format!("twitch:{}", msg.user_id),
                            submitter_platform: SubmitterPlatform::TwitchChat,
                            submitter_name: msg.display_name.clone(),
                            is_bot: false,
                            content: args,
                            submitted_at: chrono::Utc::now().to_rfc3339(),
                            source: SubmissionSource::Live,
                        };

                        match pipeline
                            .process_direct_targets(input, &target_playlists)
                            .await
                        {
                            Ok(report) if config.reply_in_chat && report.tracks_found > 0 => {
                                let playlist_label = target_playlists
                                    .iter()
                                    .map(|p| p.playlist_name.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                let reply = if report.added_count > 0 {
                                    format!(
                                        "@{} Added to {}!",
                                        msg.display_name, playlist_label
                                    )
                                } else if report.pending_count > 0 {
                                    format!(
                                        "@{} Possible duplicate — sent to approval queue.",
                                        msg.display_name
                                    )
                                } else if report.failed_count > 0 {
                                    format!(
                                        "@{} Could not add that track right now.",
                                        msg.display_name
                                    )
                                } else {
                                    String::new()
                                };
                                if !reply.is_empty() {
                                    let _ = ws
                                        .send(Message::Text(format!(
                                            "PRIVMSG #{channel} :{reply}"
                                        )))
                                        .await;
                                }
                            }
                            Ok(_) => {}
                            Err(err) => {
                                warn!(error = %err, "Twitch chat command pipeline error");
                            }
                        }
                    }
                }
                Message::Ping(data) => {
                    let _ = ws.send(Message::Pong(data)).await;
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
    }
}
