use sqlx::SqlitePool;

use crate::db::settings_repo;
use crate::error::DbError;
use crate::types::setting_keys;

/// Default privacy-preserving Discord bot reply templates.
///
/// No Discord username or user ID placeholders are included so community submissions
/// stay anonymous in both public replies and Spotify.
pub mod defaults {
    pub const TRACK_ADDED: &str =
        "Added **{track_title}** by **{artist}** to **{playlist_name}**.";
    pub const MULTI_PLAYLIST_SUMMARY: &str =
        "Processed **{track_title}** by **{artist}** across {playlist_list}.";
    pub const DUPLICATE_FLAGGED: &str =
        "Possible duplicate for **{playlist_name}** ({duplicate_reason}): **{track_title}** by **{artist}** matches **{matched_title}** by **{matched_artist}**. Approvers can review below or in the desktop queue.";
    pub const DUPLICATE_APPROVED: &str =
        "Approved and added **{track_title}** by **{artist}** to **{playlist_name}**.";
    pub const DUPLICATE_REJECTED: &str =
        "Rejected **{track_title}** by **{artist}** for **{playlist_name}**.";
    pub const NO_ROUTE_FALLBACK: &str =
        "No playlist route matched `{prefix}` in this channel.";
    pub const SPOTIFY_ERROR: &str =
        "Could not add **{track_title}** to **{playlist_name}** right now ({error_summary}). Saved locally for retry.";
    pub const UNAUTHORIZED_BUTTON: &str =
        "You are not listed as an approver for this playlist manager.";
}

/// Resolved reply templates loaded from SQLite `settings` (falling back to [`defaults`]).
#[derive(Debug, Clone)]
pub struct ReplyTemplates {
    pub track_added: String,
    pub multi_playlist_summary: String,
    pub duplicate_flagged: String,
    pub duplicate_approved: String,
    pub duplicate_rejected: String,
    pub no_route_fallback: String,
    pub spotify_error: String,
    pub unauthorized_button: String,
}

impl Default for ReplyTemplates {
    fn default() -> Self {
        Self {
            track_added: defaults::TRACK_ADDED.to_string(),
            multi_playlist_summary: defaults::MULTI_PLAYLIST_SUMMARY.to_string(),
            duplicate_flagged: defaults::DUPLICATE_FLAGGED.to_string(),
            duplicate_approved: defaults::DUPLICATE_APPROVED.to_string(),
            duplicate_rejected: defaults::DUPLICATE_REJECTED.to_string(),
            no_route_fallback: defaults::NO_ROUTE_FALLBACK.to_string(),
            spotify_error: defaults::SPOTIFY_ERROR.to_string(),
            unauthorized_button: defaults::UNAUTHORIZED_BUTTON.to_string(),
        }
    }
}

impl ReplyTemplates {
    /// Load customized templates from `settings`, falling back to built-in defaults when blank/absent.
    pub async fn load(pool: &SqlitePool) -> Result<Self, DbError> {
        let protector = crate::config::PlaintextProtector;
        let load_or = |key: &'static str, fallback: &'static str| async move {
            Ok::<String, DbError>(
                settings_repo::get_raw(pool, key, &protector)
                    .await?
                    .filter(|v| !v.trim().is_empty())
                    .unwrap_or_else(|| fallback.to_string()),
            )
        };

        Ok(Self {
            track_added: load_or(setting_keys::TEMPLATE_TRACK_ADDED, defaults::TRACK_ADDED).await?,
            multi_playlist_summary: load_or(
                setting_keys::TEMPLATE_MULTI_PLAYLIST_SUMMARY,
                defaults::MULTI_PLAYLIST_SUMMARY,
            )
            .await?,
            duplicate_flagged: load_or(
                setting_keys::TEMPLATE_DUPLICATE_FLAGGED,
                defaults::DUPLICATE_FLAGGED,
            )
            .await?,
            duplicate_approved: load_or(
                setting_keys::TEMPLATE_DUPLICATE_APPROVED,
                defaults::DUPLICATE_APPROVED,
            )
            .await?,
            duplicate_rejected: load_or(
                setting_keys::TEMPLATE_DUPLICATE_REJECTED,
                defaults::DUPLICATE_REJECTED,
            )
            .await?,
            no_route_fallback: load_or(
                setting_keys::TEMPLATE_NO_ROUTE_FALLBACK,
                defaults::NO_ROUTE_FALLBACK,
            )
            .await?,
            spotify_error: load_or(setting_keys::TEMPLATE_SPOTIFY_ERROR, defaults::SPOTIFY_ERROR)
                .await?,
            unauthorized_button: load_or(
                setting_keys::TEMPLATE_UNAUTHORIZED_BUTTON,
                defaults::UNAUTHORIZED_BUTTON,
            )
            .await?,
        })
    }
}

/// Safe placeholder values for rendering bot reply templates.
///
/// Intentionally contains **zero** Discord submitter usernames or user IDs.
#[derive(Debug, Clone, Default)]
pub struct TemplateContext {
    pub track_title: String,
    pub artist: String,
    pub all_artists: String,
    pub album: String,
    pub playlist_name: String,
    pub playlist_list: String,
    pub date: String,
    pub track_url: String,
    pub matched_title: String,
    pub matched_artist: String,
    pub duplicate_reason: String,
    pub prefix: String,
    pub pending_count: u64,
    pub error_summary: String,
}

/// Render a template using simple single-pass `{placeholder}` replacement.
///
/// Supports both canonical names (`{track_title}`, `{playlist_name}`) and convenient short
/// aliases (`{title}`, `{playlist}`, `{date}`). Unknown placeholders pass through literally.
/// Zero scripting, zero code execution, zero HTML.
pub fn render_template(template: &str, ctx: &TemplateContext) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let chars: Vec<char> = template.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        if chars[i] == '{' {
            if let Some(close_rel) = chars[i + 1..].iter().position(|&c| c == '}') {
                let close_idx = i + 1 + close_rel;
                let key: String = chars[i + 1..close_idx].iter().collect();
                let replacement = match key.as_str() {
                    "track_title" | "title" => Some(ctx.track_title.as_str()),
                    "artist" => Some(ctx.artist.as_str()),
                    "all_artists" => Some(ctx.all_artists.as_str()),
                    "album" => Some(ctx.album.as_str()),
                    "playlist_name" | "playlist" => Some(ctx.playlist_name.as_str()),
                    "playlist_list" => Some(ctx.playlist_list.as_str()),
                    "date" => Some(ctx.date.as_str()),
                    "track_url" => Some(ctx.track_url.as_str()),
                    "matched_title" => Some(ctx.matched_title.as_str()),
                    "matched_artist" => Some(ctx.matched_artist.as_str()),
                    "duplicate_reason" => Some(ctx.duplicate_reason.as_str()),
                    "prefix" => Some(ctx.prefix.as_str()),
                    "error_summary" => Some(ctx.error_summary.as_str()),
                    "pending_count" => {
                        out.push_str(&ctx.pending_count.to_string());
                        i = close_idx + 1;
                        continue;
                    }
                    _ => None,
                };

                if let Some(val) = replacement {
                    out.push_str(val);
                } else {
                    // Leave unknown placeholders verbatim.
                    out.push('{');
                    out.push_str(&key);
                    out.push('}');
                }
                i = close_idx + 1;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }

    out
}
