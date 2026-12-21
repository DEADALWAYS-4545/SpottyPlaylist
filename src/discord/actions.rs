use std::sync::Arc;

use async_trait::async_trait;
use serenity::all::ButtonStyle;
use serenity::builder::{CreateActionRow, CreateButton, CreateMessage, EditMessage};
use serenity::http::Http;
use serenity::model::channel::MessageReference;
use serenity::model::id::{ChannelId, MessageId};
use tokio::sync::RwLock;

use crate::pipeline::DiscordMessenger;

pub const APPROVE_PREFIX: &str = "cpm:approve:";
pub const REJECT_PREFIX: &str = "cpm:reject:";

/// Parse a Discord button `custom_id` into `(approval_id, approve)`.
/// Returns `None` for any component not owned by Community Playlist Manager.
pub fn parse_approval_custom_id(custom_id: &str) -> Option<(i64, bool)> {
    if let Some(id_str) = custom_id.strip_prefix(APPROVE_PREFIX) {
        let id = id_str.parse::<i64>().ok()?;
        return Some((id, true));
    }
    if let Some(id_str) = custom_id.strip_prefix(REJECT_PREFIX) {
        let id = id_str.parse::<i64>().ok()?;
        return Some((id, false));
    }
    None
}

/// Check whether a Discord user ID is explicitly permitted to resolve approvals.
pub fn is_authorized_approver(user_id: &str, approver_user_ids: &[String]) -> bool {
    let target = user_id.trim();
    if target.is_empty() {
        return false;
    }
    approver_user_ids.iter().any(|id| id.trim() == target)
}

/// Full Discord button authorization check supporting:
/// 1. Explicit numeric `approver_user_ids`
/// 2. Server Administrators (`ADMINISTRATOR` / `MANAGE_GUILD`) when `allow_server_admins` is true
/// 3. Role-based approval (`approver_role_ids` matched against the member's server roles)
/// 4. Optional case-insensitive username / display-name matching (`approver_usernames`)
#[allow(clippy::too_many_arguments)]
pub fn is_authorized_approver_extended(
    user_id: &str,
    username: &str,
    global_name: Option<&str>,
    member_role_ids: &[String],
    is_guild_admin: bool,
    approver_user_ids: &[String],
    approver_usernames: &[String],
    approver_role_ids: &[String],
    allow_server_admins: bool,
) -> bool {
    if is_authorized_approver(user_id, approver_user_ids) {
        return true;
    }
    if allow_server_admins && is_guild_admin {
        return true;
    }
    if !approver_role_ids.is_empty()
        && member_role_ids
            .iter()
            .any(|r| approver_role_ids.iter().any(|allowed| allowed.trim() == r.trim()))
    {
        return true;
    }
    if !approver_usernames.is_empty() {
        let uname = username.trim().trim_start_matches('@');
        let gname = global_name.map(|s| s.trim().trim_start_matches('@'));
        if approver_usernames.iter().any(|allowed| {
            let a = allowed.trim().trim_start_matches('@');
            !a.is_empty()
                && (a.eq_ignore_ascii_case(uname)
                    || gname.is_some_and(|g| a.eq_ignore_ascii_case(g)))
        }) {
            return true;
        }
    }
    false
}

/// Build the Approve / Reject Discord button row for a duplicate review message.
pub fn build_approval_buttons(approval_id: i64, disabled: bool) -> CreateActionRow {
    let approve_btn = CreateButton::new(format!("{APPROVE_PREFIX}{approval_id}"))
        .label("Approve")
        .style(ButtonStyle::Success)
        .disabled(disabled);
    let reject_btn = CreateButton::new(format!("{REJECT_PREFIX}{approval_id}"))
        .label("Reject")
        .style(ButtonStyle::Danger)
        .disabled(disabled);
    CreateActionRow::Buttons(vec![approve_btn, reject_btn])
}

/// Concrete [`DiscordMessenger`] backed by Serenity's active [`Http`] client.
///
/// The inner `Http` handle is populated once the gateway connects (or initialized directly
/// from the bot token) so commands and tests can share the same messenger cleanly.
pub struct SerenityMessenger {
    http: Arc<RwLock<Option<Arc<Http>>>>,
}

impl SerenityMessenger {
    pub fn new(http: Arc<RwLock<Option<Arc<Http>>>>) -> Self {
        Self { http }
    }

    async fn get_http(&self) -> Result<Arc<Http>, String> {
        self.http
            .read()
            .await
            .clone()
            .ok_or_else(|| "Discord HTTP client is not connected".to_string())
    }
}

#[async_trait]
impl DiscordMessenger for SerenityMessenger {
    async fn send_reply(
        &self,
        channel_id: &str,
        reply_to_message_id: &str,
        content: &str,
    ) -> Result<String, String> {
        let http = self.get_http().await?;
        let ch = parse_channel_id(channel_id)?;
        let msg_ref = parse_message_id(reply_to_message_id).ok().map(|mid| {
            MessageReference::new(serenity::model::channel::MessageReferenceKind::Default, ch)
                .message_id(mid)
                .fail_if_not_exists(false)
        });

        let mut builder = CreateMessage::new().content(content);
        if let Some(reference) = msg_ref {
            builder = builder.reference_message(reference);
        }

        let sent = ch
            .send_message(&http, builder)
            .await
            .map_err(|e| e.to_string())?;
        Ok(sent.id.to_string())
    }

    async fn send_approval_prompt(
        &self,
        channel_id: &str,
        reply_to_message_id: &str,
        approval_id: i64,
        content: &str,
    ) -> Result<String, String> {
        let http = self.get_http().await?;
        let ch = parse_channel_id(channel_id)?;
        let msg_ref = parse_message_id(reply_to_message_id).ok().map(|mid| {
            MessageReference::new(serenity::model::channel::MessageReferenceKind::Default, ch)
                .message_id(mid)
                .fail_if_not_exists(false)
        });

        let mut builder = CreateMessage::new()
            .content(content)
            .components(vec![build_approval_buttons(approval_id, false)]);
        if let Some(reference) = msg_ref {
            builder = builder.reference_message(reference);
        }

        let sent = ch
            .send_message(&http, builder)
            .await
            .map_err(|e| e.to_string())?;
        Ok(sent.id.to_string())
    }

    async fn edit_approval_prompt_resolved(
        &self,
        channel_id: &str,
        message_id: &str,
        content: &str,
    ) -> Result<(), String> {
        let http = self.get_http().await?;
        let ch = parse_channel_id(channel_id)?;
        let mid = parse_message_id(message_id)?;
        let edit = EditMessage::new()
            .content(content)
            .components(vec![build_approval_buttons(0, true)]);
        ch.edit_message(&http, mid, edit)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    async fn delete_message(&self, channel_id: &str, message_id: &str) -> Result<(), String> {
        let http = self.get_http().await?;
        let ch = parse_channel_id(channel_id)?;
        let mid = parse_message_id(message_id)?;
        ch.delete_message(&http, mid)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

fn parse_channel_id(raw: &str) -> Result<ChannelId, String> {
    raw.trim()
        .parse::<u64>()
        .map(ChannelId::new)
        .map_err(|_| format!("invalid Discord channel ID: {raw}"))
}

fn parse_message_id(raw: &str) -> Result<MessageId, String> {
    raw.trim()
        .parse::<u64>()
        .map(MessageId::new)
        .map_err(|_| format!("invalid Discord message ID: {raw}"))
}
