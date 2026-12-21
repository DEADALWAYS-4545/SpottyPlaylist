use sqlx::{Row, SqlitePool};
use std::collections::BTreeMap;

use crate::config::SecretProtector;
use crate::db::now_utc_iso;
use crate::error::DbError;
use crate::types::{
    setting_keys, BootstrapPolicy, DiscordCredentials, FullSettingsDraft, NewRoutingRule,
    PlaylistTarget, SecretString, SensitivityPreset, SpotifyCredentials, TwitchCommandRule,
    TwitchCredentials, TwitchRewardRule, TwitchRolePolicy, UiTheme,
};

/// Read a single setting value (unprotecting if stored with `is_secret = 1`).
pub async fn get_raw(
    pool: &SqlitePool,
    key: &str,
    protector: &dyn SecretProtector,
) -> Result<Option<String>, DbError> {
    let row = sqlx::query("SELECT value, is_secret FROM settings WHERE key = ?1")
        .bind(key)
        .fetch_optional(pool)
        .await?;

    let Some(row) = row else {
        return Ok(None);
    };

    let stored: String = row.try_get("value")?;
    let is_secret: i64 = row.try_get("is_secret")?;
    if is_secret == 1 {
        Ok(Some(protector.unprotect(&stored)?))
    } else {
        Ok(Some(stored))
    }
}

/// Upsert a non-secret setting.
pub async fn set_plain(pool: &SqlitePool, key: &str, value: &str) -> Result<(), DbError> {
    let now = now_utc_iso();
    sqlx::query(
        r#"
        INSERT INTO settings (key, value, is_secret, updated_at)
        VALUES (?1, ?2, 0, ?3)
        ON CONFLICT(key) DO UPDATE SET
            value = excluded.value,
            is_secret = 0,
            updated_at = excluded.updated_at
        "#,
    )
    .bind(key)
    .bind(value)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

/// Upsert a secret setting through the configured [`SecretProtector`].
pub async fn set_secret(
    pool: &SqlitePool,
    key: &str,
    plaintext: &str,
    protector: &dyn SecretProtector,
) -> Result<(), DbError> {
    let protected = protector.protect(plaintext)?;
    let now = now_utc_iso();
    sqlx::query(
        r#"
        INSERT INTO settings (key, value, is_secret, updated_at)
        VALUES (?1, ?2, 1, ?3)
        ON CONFLICT(key) DO UPDATE SET
            value = excluded.value,
            is_secret = 1,
            updated_at = excluded.updated_at
        "#,
    )
    .bind(key)
    .bind(protected)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_bool(pool: &SqlitePool, key: &str, default: bool) -> Result<bool, DbError> {
    let row = sqlx::query("SELECT value FROM settings WHERE key = ?1")
        .bind(key)
        .fetch_optional(pool)
        .await?;
    let Some(row) = row else {
        return Ok(default);
    };
    let val: String = row.try_get("value")?;
    Ok(val.eq_ignore_ascii_case("true") || val == "1")
}

pub async fn set_bool(pool: &SqlitePool, key: &str, value: bool) -> Result<(), DbError> {
    set_plain(pool, key, if value { "true" } else { "false" }).await
}

/// Load host Spotify credentials from SQLite.
pub async fn load_spotify_credentials(
    pool: &SqlitePool,
    protector: &dyn SecretProtector,
) -> Result<SpotifyCredentials, DbError> {
    let client_id = get_raw(pool, setting_keys::SPOTIFY_CLIENT_ID, protector)
        .await?
        .unwrap_or_default();
    let client_secret = get_raw(pool, setting_keys::SPOTIFY_CLIENT_SECRET, protector)
        .await?
        .unwrap_or_default();
    let refresh_token = get_raw(pool, setting_keys::SPOTIFY_REFRESH_TOKEN, protector)
        .await?
        .unwrap_or_default();
    let market = get_raw(pool, setting_keys::SPOTIFY_MARKET, protector)
        .await?
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    Ok(SpotifyCredentials {
        client_id,
        client_secret: SecretString::new(client_secret),
        refresh_token: SecretString::new(refresh_token),
        market,
    })
}

/// Atomically persist a rotated Spotify `refresh_token`.
pub async fn save_spotify_refresh_token(
    pool: &SqlitePool,
    new_refresh_token: &str,
    protector: &dyn SecretProtector,
) -> Result<(), DbError> {
    set_secret(pool, setting_keys::SPOTIFY_REFRESH_TOKEN, new_refresh_token, protector).await
}

/// Load Discord bot credentials and approver user IDs.
pub async fn load_discord_credentials(
    pool: &SqlitePool,
    protector: &dyn SecretProtector,
) -> Result<DiscordCredentials, DbError> {
    let bot_token = get_raw(pool, setting_keys::DISCORD_BOT_TOKEN, protector)
        .await?
        .unwrap_or_default();
    let approvers_raw = get_raw(pool, setting_keys::DISCORD_APPROVER_USER_IDS, protector)
        .await?
        .unwrap_or_else(|| "[]".to_string());
    let approver_user_ids: Vec<String> = serde_json::from_str(&approvers_raw)?;

    Ok(DiscordCredentials {
        bot_token: SecretString::new(bot_token),
        approver_user_ids,
    })
}

pub async fn get_dedup_sensitivity(pool: &SqlitePool) -> Result<SensitivityPreset, DbError> {
    let row = sqlx::query("SELECT value FROM settings WHERE key = ?1")
        .bind(setting_keys::DEDUP_SENSITIVITY)
        .fetch_optional(pool)
        .await?;
    match row {
        Some(r) => r.try_get::<String, _>("value")?.parse(),
        None => Ok(SensitivityPreset::Balanced),
    }
}

pub async fn get_bootstrap_policy(pool: &SqlitePool) -> Result<BootstrapPolicy, DbError> {
    let row = sqlx::query("SELECT value FROM settings WHERE key = ?1")
        .bind(setting_keys::CATCHUP_BOOTSTRAP_POLICY)
        .fetch_optional(pool)
        .await?;
    match row {
        Some(r) => r.try_get::<String, _>("value")?.parse(),
        None => Ok(BootstrapPolicy::StartFromNow),
    }
}

pub async fn get_u64(pool: &SqlitePool, key: &str, default: u64) -> Result<u64, DbError> {
    let row = sqlx::query("SELECT value FROM settings WHERE key = ?1")
        .bind(key)
        .fetch_optional(pool)
        .await?;
    let Some(row) = row else {
        return Ok(default);
    };
    let val: String = row.try_get("value")?;
    Ok(val.trim().parse::<u64>().unwrap_or(default))
}

pub async fn get_f64(pool: &SqlitePool, key: &str, default: f64) -> Result<f64, DbError> {
    let row = sqlx::query("SELECT value FROM settings WHERE key = ?1")
        .bind(key)
        .fetch_optional(pool)
        .await?;
    let Some(row) = row else {
        return Ok(default);
    };
    let val: String = row.try_get("value")?;
    Ok(val.trim().parse::<f64>().unwrap_or(default))
}

/// Read non-secret runtime behavior settings from SQLite into a typed snapshot.
#[derive(Debug, Clone)]
pub struct RuntimeSettings {
    pub reply_to_submissions: bool,
    pub auto_delete_message: bool,
    pub ignore_bot_messages: bool,
    pub allow_multiple_links: bool,
    pub approver_only_feedback: bool,
    pub resolve_short_links: bool,
    pub dedup_sensitivity: SensitivityPreset,
    pub check_live_playlist_cache: bool,
    pub fuzzy_threshold: f64,
    pub catchup_enabled_on_startup: bool,
    pub bootstrap_policy: BootstrapPolicy,
    pub bootstrap_backfill_limit: u64,
    pub paused: bool,
    pub approver_user_ids: Vec<String>,
    pub approver_usernames: Vec<String>,
    pub approver_role_ids: Vec<String>,
    pub allow_server_admins: bool,
}

impl Default for RuntimeSettings {
    fn default() -> Self {
        Self {
            reply_to_submissions: true,
            auto_delete_message: false,
            ignore_bot_messages: true,
            allow_multiple_links: true,
            approver_only_feedback: true,
            resolve_short_links: true,
            dedup_sensitivity: SensitivityPreset::Balanced,
            check_live_playlist_cache: true,
            fuzzy_threshold: 0.92,
            catchup_enabled_on_startup: true,
            bootstrap_policy: BootstrapPolicy::StartFromNow,
            bootstrap_backfill_limit: 50,
            paused: false,
            approver_user_ids: Vec::new(),
            approver_usernames: Vec::new(),
            approver_role_ids: Vec::new(),
            allow_server_admins: true,
        }
    }
}

pub async fn load_runtime_settings(pool: &SqlitePool) -> Result<RuntimeSettings, DbError> {
    let approver_user_ids = load_string_vec(pool, setting_keys::DISCORD_APPROVER_USER_IDS).await?;
    let approver_usernames = load_string_vec(pool, setting_keys::DISCORD_APPROVER_USERNAMES).await?;
    let approver_role_ids = load_string_vec(pool, setting_keys::DISCORD_APPROVER_ROLE_IDS).await?;

    Ok(RuntimeSettings {
        reply_to_submissions: get_bool(pool, setting_keys::DISCORD_REPLY_TO_SUBMISSIONS, true)
            .await?,
        auto_delete_message: get_bool(pool, setting_keys::DISCORD_AUTO_DELETE_MESSAGE, false)
            .await?,
        ignore_bot_messages: get_bool(pool, setting_keys::DISCORD_IGNORE_BOT_MESSAGES, true)
            .await?,
        allow_multiple_links: get_bool(pool, setting_keys::DISCORD_ALLOW_MULTIPLE_LINKS, true)
            .await?,
        approver_only_feedback: get_bool(pool, setting_keys::DISCORD_APPROVER_ONLY_FEEDBACK, true)
            .await?,
        resolve_short_links: get_bool(pool, setting_keys::DISCORD_RESOLVE_SHORT_LINKS, true)
            .await?,
        dedup_sensitivity: get_dedup_sensitivity(pool).await?,
        check_live_playlist_cache: get_bool(pool, setting_keys::DEDUP_CHECK_LIVE_CACHE, true)
            .await?,
        fuzzy_threshold: get_f64(pool, setting_keys::DEDUP_FUZZY_THRESHOLD, 0.92)
            .await?
            .clamp(0.5, 1.0),
        catchup_enabled_on_startup: get_bool(pool, setting_keys::CATCHUP_ENABLED_ON_STARTUP, true)
            .await?,
        bootstrap_policy: get_bootstrap_policy(pool).await?,
        bootstrap_backfill_limit: get_u64(
            pool,
            setting_keys::CATCHUP_BOOTSTRAP_BACKFILL_LIMIT,
            50,
        )
        .await?
        .clamp(1, 500),
        paused: get_bool(pool, setting_keys::APP_PAUSED, false).await?,
        approver_user_ids,
        approver_usernames,
        approver_role_ids,
        allow_server_admins: get_bool(pool, setting_keys::DISCORD_ALLOW_SERVER_ADMINS, true)
            .await?,
    })
}

async fn load_string_vec(pool: &SqlitePool, key: &str) -> Result<Vec<String>, DbError> {
    let row = sqlx::query("SELECT value FROM settings WHERE key = ?1")
        .bind(key)
        .fetch_optional(pool)
        .await?;
    match row {
        Some(r) => Ok(serde_json::from_str(&r.try_get::<String, _>("value")?)?),
        None => Ok(Vec::new()),
    }
}

/// Export settings as a key-value map; excludes `is_secret = 1` entries unless `include_secrets` is true.
pub async fn export_settings(
    pool: &SqlitePool,
    include_secrets: bool,
    protector: &dyn SecretProtector,
) -> Result<BTreeMap<String, String>, DbError> {
    let rows = if include_secrets {
        sqlx::query("SELECT key, value, is_secret FROM settings ORDER BY key ASC")
            .fetch_all(pool)
            .await?
    } else {
        sqlx::query("SELECT key, value, is_secret FROM settings WHERE is_secret = 0 ORDER BY key ASC")
            .fetch_all(pool)
            .await?
    };

    let mut out = BTreeMap::new();
    for row in rows {
        let key: String = row.try_get("key")?;
        let raw: String = row.try_get("value")?;
        let is_secret: i64 = row.try_get("is_secret")?;
        let val = if is_secret == 1 {
            protector.unprotect(&raw)?
        } else {
            raw
        };
        out.insert(key, val);
    }
    Ok(out)
}

/// Load the complete editable settings draft for the Settings & Setup Wizard screens.
pub async fn load_full_settings_draft(
    pool: &SqlitePool,
    protector: &dyn SecretProtector,
) -> Result<FullSettingsDraft, DbError> {
    let def = FullSettingsDraft::default();
    let rt = load_runtime_settings(pool).await?;
    let spotify = load_spotify_credentials(pool, protector).await?;
    let discord = load_discord_credentials(pool, protector).await?;

    let ui_theme = match sqlx::query("SELECT value FROM settings WHERE key = ?1")
        .bind(setting_keys::UI_THEME)
        .fetch_optional(pool)
        .await?
    {
        Some(r) => r
            .try_get::<String, _>("value")?
            .parse::<UiTheme>()
            .unwrap_or(UiTheme::Dark),
        None => UiTheme::Dark,
    };

    let twitch_chat_command = get_raw(pool, setting_keys::TWITCH_CHAT_COMMAND, protector)
        .await?
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "!sr".to_string());
    let twitch_chat_role_policy = get_raw(pool, setting_keys::TWITCH_CHAT_ROLE_POLICY, protector)
        .await?
        .and_then(|s| s.parse::<TwitchRolePolicy>().ok())
        .unwrap_or(TwitchRolePolicy::Everyone);
    let twitch_chat_playlists = load_playlist_targets_with_fallback(
        pool,
        protector,
        setting_keys::TWITCH_CHAT_PLAYLISTS,
        setting_keys::TWITCH_CHAT_PLAYLIST_ID,
        setting_keys::TWITCH_CHAT_PLAYLIST_NAME,
    )
    .await?;
    let twitch_reward_filter = get_raw(pool, setting_keys::TWITCH_REWARD_FILTER, protector)
        .await?
        .unwrap_or_default();
    let twitch_rewards_playlists = load_playlist_targets_with_fallback(
        pool,
        protector,
        setting_keys::TWITCH_REWARDS_PLAYLISTS,
        setting_keys::TWITCH_REWARDS_PLAYLIST_ID,
        setting_keys::TWITCH_REWARDS_PLAYLIST_NAME,
    )
    .await?;
    let twitch_reward_rules = load_twitch_reward_rules_with_fallback(
        pool,
        protector,
        &twitch_reward_filter,
        &twitch_rewards_playlists,
    )
    .await?;
    let twitch_command_rules = load_twitch_command_rules_with_fallback(
        pool,
        protector,
        &twitch_chat_command,
        twitch_chat_role_policy,
        &twitch_chat_playlists,
    )
    .await?;

    let get_tmpl = |key: &'static str, fallback: String| async move {
        Ok::<String, DbError>(
            get_raw(pool, key, protector)
                .await?
                .filter(|v| !v.trim().is_empty())
                .unwrap_or(fallback),
        )
    };

    Ok(FullSettingsDraft {
        setup_completed: get_bool(pool, setting_keys::SETUP_COMPLETED, false).await?,
        spotify_client_id: spotify.client_id,
        spotify_client_secret: spotify.client_secret.expose().to_string(),
        spotify_refresh_token: spotify.refresh_token.expose().to_string(),
        spotify_market: spotify.market.unwrap_or_default(),
        discord_bot_token: discord.bot_token.expose().to_string(),
        approver_user_ids: rt.approver_user_ids,
        approver_usernames: rt.approver_usernames,
        approver_role_ids: rt.approver_role_ids,
        discord_allow_server_admins: rt.allow_server_admins,
        discord_auto_delete_message: rt.auto_delete_message,
        discord_reply_to_submissions: rt.reply_to_submissions,
        discord_ignore_bot_messages: rt.ignore_bot_messages,
        discord_allow_multiple_links: rt.allow_multiple_links,
        discord_approver_only_feedback: rt.approver_only_feedback,
        discord_resolve_short_links: rt.resolve_short_links,
        secrets_dpapi_enabled: get_bool(
            pool,
            setting_keys::SECRETS_DPAPI_ENABLED,
            cfg!(target_os = "windows"),
        )
        .await?,
        twitch_enabled: get_bool(pool, setting_keys::TWITCH_ENABLED, false).await?,
        twitch_client_id: get_raw(pool, setting_keys::TWITCH_CLIENT_ID, protector)
            .await?
            .unwrap_or_default(),
        twitch_client_secret: get_raw(pool, setting_keys::TWITCH_CLIENT_SECRET, protector)
            .await?
            .unwrap_or_default(),
        twitch_refresh_token: get_raw(pool, setting_keys::TWITCH_REFRESH_TOKEN, protector)
            .await?
            .unwrap_or_default(),
        twitch_broadcaster_id: get_raw(pool, setting_keys::TWITCH_BROADCASTER_ID, protector)
            .await?
            .unwrap_or_default(),
        twitch_channel_login: get_raw(pool, setting_keys::TWITCH_CHANNEL_LOGIN, protector)
            .await?
            .unwrap_or_default(),
        twitch_target_channel: get_raw(pool, setting_keys::TWITCH_TARGET_CHANNEL, protector)
            .await?
            .unwrap_or_default(),
        twitch_bot_client_id: get_raw(pool, setting_keys::TWITCH_BOT_CLIENT_ID, protector)
            .await?
            .unwrap_or_default(),
        twitch_bot_refresh_token: get_raw(pool, setting_keys::TWITCH_BOT_REFRESH_TOKEN, protector)
            .await?
            .unwrap_or_default(),
        twitch_bot_user_id: get_raw(pool, setting_keys::TWITCH_BOT_USER_ID, protector)
            .await?
            .unwrap_or_default(),
        twitch_bot_login: get_raw(pool, setting_keys::TWITCH_BOT_LOGIN, protector)
            .await?
            .unwrap_or_default(),
        twitch_chat_enabled: get_bool(pool, setting_keys::TWITCH_CHAT_ENABLED, true).await?,
        twitch_chat_command,
        twitch_chat_role_policy,
        twitch_chat_playlist_id: get_raw(pool, setting_keys::TWITCH_CHAT_PLAYLIST_ID, protector)
            .await?
            .unwrap_or_default(),
        twitch_chat_playlist_name: get_raw(pool, setting_keys::TWITCH_CHAT_PLAYLIST_NAME, protector)
            .await?
            .unwrap_or_default(),
        twitch_chat_playlists,
        twitch_command_rules,
        twitch_rewards_enabled: get_bool(pool, setting_keys::TWITCH_REWARDS_ENABLED, true).await?,
        twitch_reward_filter,
        twitch_rewards_playlist_id: get_raw(
            pool,
            setting_keys::TWITCH_REWARDS_PLAYLIST_ID,
            protector,
        )
        .await?
        .unwrap_or_default(),
        twitch_rewards_playlist_name: get_raw(
            pool,
            setting_keys::TWITCH_REWARDS_PLAYLIST_NAME,
            protector,
        )
        .await?
        .unwrap_or_default(),
        twitch_rewards_playlists,
        twitch_reward_rules,
        twitch_auto_update_redemption: get_bool(
            pool,
            setting_keys::TWITCH_AUTO_UPDATE_REDEMPTION,
            true,
        )
        .await?,
        twitch_reply_in_chat: get_bool(pool, setting_keys::TWITCH_REPLY_IN_CHAT, true).await?,
        updater_manifest_url: get_raw(pool, setting_keys::UPDATER_MANIFEST_URL, protector)
            .await?
            .unwrap_or_default(),
        updater_check_on_startup: get_bool(pool, setting_keys::UPDATER_CHECK_ON_STARTUP, true)
            .await?,
        updater_include_beta: get_bool(pool, setting_keys::UPDATER_INCLUDE_BETA, false).await?,
        dedup_sensitivity: rt.dedup_sensitivity,
        dedup_check_live_cache: rt.check_live_playlist_cache,
        dedup_fuzzy_threshold: rt.fuzzy_threshold,
        catchup_enabled_on_startup: rt.catchup_enabled_on_startup,
        catchup_bootstrap_policy: rt.bootstrap_policy,
        catchup_bootstrap_backfill_limit: rt.bootstrap_backfill_limit,
        app_paused: rt.paused,
        app_close_to_tray: get_bool(pool, setting_keys::APP_CLOSE_TO_TRAY, true).await?,
        ui_theme,
        ui_zoom_percent: get_u64(pool, setting_keys::UI_ZOOM_PERCENT, 100)
            .await?
            .clamp(100, 175) as u32,
        template_track_added: get_tmpl(
            setting_keys::TEMPLATE_TRACK_ADDED,
            def.template_track_added,
        )
        .await?,
        template_multi_playlist_summary: get_tmpl(
            setting_keys::TEMPLATE_MULTI_PLAYLIST_SUMMARY,
            def.template_multi_playlist_summary,
        )
        .await?,
        template_duplicate_flagged: get_tmpl(
            setting_keys::TEMPLATE_DUPLICATE_FLAGGED,
            def.template_duplicate_flagged,
        )
        .await?,
        template_duplicate_approved: get_tmpl(
            setting_keys::TEMPLATE_DUPLICATE_APPROVED,
            def.template_duplicate_approved,
        )
        .await?,
        template_duplicate_rejected: get_tmpl(
            setting_keys::TEMPLATE_DUPLICATE_REJECTED,
            def.template_duplicate_rejected,
        )
        .await?,
        template_no_route_fallback: get_tmpl(
            setting_keys::TEMPLATE_NO_ROUTE_FALLBACK,
            def.template_no_route_fallback,
        )
        .await?,
        template_spotify_error: get_tmpl(
            setting_keys::TEMPLATE_SPOTIFY_ERROR,
            def.template_spotify_error,
        )
        .await?,
        template_unauthorized_button: get_tmpl(
            setting_keys::TEMPLATE_UNAUTHORIZED_BUTTON,
            def.template_unauthorized_button,
        )
        .await?,
    })
}

/// Persist all editable settings from [`FullSettingsDraft`] into SQLite.
pub async fn save_full_settings_draft(
    pool: &SqlitePool,
    draft: &FullSettingsDraft,
    protector: &dyn SecretProtector,
) -> Result<(), DbError> {
    set_bool(pool, setting_keys::SETUP_COMPLETED, draft.setup_completed).await?;
    set_plain(
        pool,
        setting_keys::SPOTIFY_CLIENT_ID,
        draft.spotify_client_id.trim(),
    )
    .await?;
    set_secret(
        pool,
        setting_keys::SPOTIFY_CLIENT_SECRET,
        draft.spotify_client_secret.trim(),
        protector,
    )
    .await?;
    set_secret(
        pool,
        setting_keys::SPOTIFY_REFRESH_TOKEN,
        draft.spotify_refresh_token.trim(),
        protector,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::SPOTIFY_MARKET,
        draft.spotify_market.trim(),
    )
    .await?;
    set_secret(
        pool,
        setting_keys::DISCORD_BOT_TOKEN,
        draft.discord_bot_token.trim(),
        protector,
    )
    .await?;
    let approvers_clean: Vec<String> = draft
        .approver_user_ids
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    set_plain(
        pool,
        setting_keys::DISCORD_APPROVER_USER_IDS,
        &serde_json::to_string(&approvers_clean)?,
    )
    .await?;
    let usernames_clean: Vec<String> = draft
        .approver_usernames
        .iter()
        .map(|s| s.trim().trim_start_matches('@').to_string())
        .filter(|s| !s.is_empty())
        .collect();
    set_plain(
        pool,
        setting_keys::DISCORD_APPROVER_USERNAMES,
        &serde_json::to_string(&usernames_clean)?,
    )
    .await?;
    let roles_clean: Vec<String> = draft
        .approver_role_ids
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    set_plain(
        pool,
        setting_keys::DISCORD_APPROVER_ROLE_IDS,
        &serde_json::to_string(&roles_clean)?,
    )
    .await?;
    set_bool(
        pool,
        setting_keys::DISCORD_ALLOW_SERVER_ADMINS,
        draft.discord_allow_server_admins,
    )
    .await?;
    set_bool(
        pool,
        setting_keys::DISCORD_AUTO_DELETE_MESSAGE,
        draft.discord_auto_delete_message,
    )
    .await?;
    set_bool(
        pool,
        setting_keys::DISCORD_REPLY_TO_SUBMISSIONS,
        draft.discord_reply_to_submissions,
    )
    .await?;
    set_bool(
        pool,
        setting_keys::DISCORD_IGNORE_BOT_MESSAGES,
        draft.discord_ignore_bot_messages,
    )
    .await?;
    set_bool(
        pool,
        setting_keys::DISCORD_ALLOW_MULTIPLE_LINKS,
        draft.discord_allow_multiple_links,
    )
    .await?;
    set_bool(
        pool,
        setting_keys::DISCORD_APPROVER_ONLY_FEEDBACK,
        draft.discord_approver_only_feedback,
    )
    .await?;
    set_bool(
        pool,
        setting_keys::DISCORD_RESOLVE_SHORT_LINKS,
        draft.discord_resolve_short_links,
    )
    .await?;
    set_bool(
        pool,
        setting_keys::SECRETS_DPAPI_ENABLED,
        draft.secrets_dpapi_enabled,
    )
    .await?;
    set_bool(pool, setting_keys::TWITCH_ENABLED, draft.twitch_enabled).await?;
    set_plain(
        pool,
        setting_keys::TWITCH_CLIENT_ID,
        draft.twitch_client_id.trim(),
    )
    .await?;
    set_secret(
        pool,
        setting_keys::TWITCH_CLIENT_SECRET,
        draft.twitch_client_secret.trim(),
        protector,
    )
    .await?;
    set_secret(
        pool,
        setting_keys::TWITCH_REFRESH_TOKEN,
        draft.twitch_refresh_token.trim(),
        protector,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TWITCH_BROADCASTER_ID,
        draft.twitch_broadcaster_id.trim(),
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TWITCH_CHANNEL_LOGIN,
        draft.twitch_channel_login.trim().to_lowercase().trim_start_matches('#'),
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TWITCH_TARGET_CHANNEL,
        draft.twitch_target_channel.trim().to_lowercase().trim_start_matches('#'),
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TWITCH_BOT_CLIENT_ID,
        draft.twitch_bot_client_id.trim(),
    )
    .await?;
    set_secret(
        pool,
        setting_keys::TWITCH_BOT_REFRESH_TOKEN,
        draft.twitch_bot_refresh_token.trim(),
        protector,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TWITCH_BOT_USER_ID,
        draft.twitch_bot_user_id.trim(),
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TWITCH_BOT_LOGIN,
        draft.twitch_bot_login.trim().to_lowercase().trim_start_matches('#'),
    )
    .await?;
    set_bool(
        pool,
        setting_keys::TWITCH_CHAT_ENABLED,
        draft.twitch_chat_enabled,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TWITCH_CHAT_COMMAND,
        draft.twitch_chat_command.trim(),
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TWITCH_CHAT_ROLE_POLICY,
        draft.twitch_chat_role_policy.as_str(),
    )
    .await?;
    let (chat_first_id, chat_first_name) = draft
        .twitch_chat_playlists
        .first()
        .map(|p| (p.playlist_id.trim(), p.playlist_name.trim()))
        .unwrap_or((
            draft.twitch_chat_playlist_id.trim(),
            draft.twitch_chat_playlist_name.trim(),
        ));
    set_plain(pool, setting_keys::TWITCH_CHAT_PLAYLIST_ID, chat_first_id).await?;
    set_plain(
        pool,
        setting_keys::TWITCH_CHAT_PLAYLIST_NAME,
        chat_first_name,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TWITCH_CHAT_PLAYLISTS,
        &serde_json::to_string(&draft.twitch_chat_playlists)?,
    )
    .await?;
    set_bool(
        pool,
        setting_keys::TWITCH_REWARDS_ENABLED,
        draft.twitch_rewards_enabled,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TWITCH_REWARD_FILTER,
        draft.twitch_reward_filter.trim(),
    )
    .await?;
    let (rew_first_id, rew_first_name) = draft
        .twitch_rewards_playlists
        .first()
        .map(|p| (p.playlist_id.trim(), p.playlist_name.trim()))
        .unwrap_or((
            draft.twitch_rewards_playlist_id.trim(),
            draft.twitch_rewards_playlist_name.trim(),
        ));
    set_plain(pool, setting_keys::TWITCH_REWARDS_PLAYLIST_ID, rew_first_id).await?;
    set_plain(
        pool,
        setting_keys::TWITCH_REWARDS_PLAYLIST_NAME,
        rew_first_name,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TWITCH_REWARDS_PLAYLISTS,
        &serde_json::to_string(&draft.twitch_rewards_playlists)?,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TWITCH_REWARD_RULES,
        &serde_json::to_string(&draft.twitch_reward_rules)?,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TWITCH_COMMAND_RULES,
        &serde_json::to_string(&draft.twitch_command_rules)?,
    )
    .await?;
    set_bool(
        pool,
        setting_keys::TWITCH_AUTO_UPDATE_REDEMPTION,
        draft.twitch_auto_update_redemption,
    )
    .await?;
    set_bool(
        pool,
        setting_keys::TWITCH_REPLY_IN_CHAT,
        draft.twitch_reply_in_chat,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::UPDATER_MANIFEST_URL,
        draft.updater_manifest_url.trim(),
    )
    .await?;
    set_bool(
        pool,
        setting_keys::UPDATER_CHECK_ON_STARTUP,
        draft.updater_check_on_startup,
    )
    .await?;
    set_bool(
        pool,
        setting_keys::UPDATER_INCLUDE_BETA,
        draft.updater_include_beta,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::DEDUP_SENSITIVITY,
        draft.dedup_sensitivity.as_str(),
    )
    .await?;
    set_bool(
        pool,
        setting_keys::DEDUP_CHECK_LIVE_CACHE,
        draft.dedup_check_live_cache,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::DEDUP_FUZZY_THRESHOLD,
        &format!("{:.2}", draft.dedup_fuzzy_threshold.clamp(0.5, 1.0)),
    )
    .await?;
    set_bool(
        pool,
        setting_keys::CATCHUP_ENABLED_ON_STARTUP,
        draft.catchup_enabled_on_startup,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::CATCHUP_BOOTSTRAP_POLICY,
        draft.catchup_bootstrap_policy.as_str(),
    )
    .await?;
    set_plain(
        pool,
        setting_keys::CATCHUP_BOOTSTRAP_BACKFILL_LIMIT,
        &draft.catchup_bootstrap_backfill_limit.clamp(1, 500).to_string(),
    )
    .await?;
    set_bool(pool, setting_keys::APP_PAUSED, draft.app_paused).await?;
    set_bool(pool, setting_keys::APP_CLOSE_TO_TRAY, draft.app_close_to_tray).await?;
    set_plain(pool, setting_keys::UI_THEME, draft.ui_theme.as_str()).await?;
    set_plain(
        pool,
        setting_keys::UI_ZOOM_PERCENT,
        &draft.ui_zoom_percent.clamp(100, 175).to_string(),
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TEMPLATE_TRACK_ADDED,
        &draft.template_track_added,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TEMPLATE_MULTI_PLAYLIST_SUMMARY,
        &draft.template_multi_playlist_summary,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TEMPLATE_DUPLICATE_FLAGGED,
        &draft.template_duplicate_flagged,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TEMPLATE_DUPLICATE_APPROVED,
        &draft.template_duplicate_approved,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TEMPLATE_DUPLICATE_REJECTED,
        &draft.template_duplicate_rejected,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TEMPLATE_NO_ROUTE_FALLBACK,
        &draft.template_no_route_fallback,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TEMPLATE_SPOTIFY_ERROR,
        &draft.template_spotify_error,
    )
    .await?;
    set_plain(
        pool,
        setting_keys::TEMPLATE_UNAUTHORIZED_BUTTON,
        &draft.template_unauthorized_button,
    )
    .await?;
    Ok(())
}

/// Import a validated backup bundle's settings and routing rules atomically.
pub async fn import_backup_atomic(
    pool: &SqlitePool,
    settings: &BTreeMap<String, String>,
    rules: &[NewRoutingRule],
    replace_rules: bool,
    protector: &dyn SecretProtector,
) -> Result<(usize, usize), DbError> {
    let mut tx = pool.begin().await?;
    let now = now_utc_iso();

    for (key, value) in settings {
        let is_secret = matches!(
            key.as_str(),
            setting_keys::SPOTIFY_CLIENT_SECRET
                | setting_keys::SPOTIFY_REFRESH_TOKEN
                | setting_keys::DISCORD_BOT_TOKEN
                | setting_keys::TWITCH_CLIENT_SECRET
                | setting_keys::TWITCH_REFRESH_TOKEN
                | setting_keys::TWITCH_BOT_REFRESH_TOKEN
        );
        let stored = if is_secret {
            protector.protect(value)?
        } else {
            value.clone()
        };
        sqlx::query(
            r#"
            INSERT INTO settings (key, value, is_secret, updated_at)
            VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(key) DO UPDATE SET
                value = excluded.value,
                is_secret = excluded.is_secret,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(key)
        .bind(stored)
        .bind(if is_secret { 1_i64 } else { 0_i64 })
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }

    if replace_rules {
        sqlx::query("DELETE FROM routing_rules")
            .execute(&mut *tx)
            .await?;
    }

    let mut imported_rules = 0_usize;
    for rule in rules {
        crate::db::parse_snowflake(&rule.discord_channel_id)?;
        sqlx::query(
            r#"
            INSERT OR IGNORE INTO routing_rules (
                discord_guild_id, discord_channel_id, discord_channel_name,
                rule_mode, prefix, is_fallback, target_playlist_id,
                target_playlist_name, priority, enabled, created_at, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)
            "#,
        )
        .bind(rule.discord_guild_id.as_deref())
        .bind(rule.discord_channel_id.trim())
        .bind(&rule.discord_channel_name)
        .bind(rule.rule_mode.as_str())
        .bind(rule.prefix.as_deref().map(str::trim))
        .bind(if rule.is_fallback { 1_i64 } else { 0_i64 })
        .bind(rule.target_playlist_id.trim())
        .bind(&rule.target_playlist_name)
        .bind(rule.priority)
        .bind(if rule.enabled { 1_i64 } else { 0_i64 })
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        imported_rules += 1;
    }

    tx.commit().await?;
    Ok((settings.len(), imported_rules))
}

/// Atomically migrate all `is_secret = 1` rows in `settings` to the current mode of `protector`
/// (e.g., plaintext -> `dpapi:v1:...` on upgrade, or `dpapi:v1:...` -> plaintext for migration).
///
/// Returns the number of secret rows re-written.
pub async fn migrate_secret_protection(
    pool: &SqlitePool,
    protector: &dyn SecretProtector,
) -> Result<usize, DbError> {
    let mut tx = pool.begin().await?;
    let rows = sqlx::query("SELECT key, value FROM settings WHERE is_secret = 1")
        .fetch_all(&mut *tx)
        .await?;

    let now = now_utc_iso();
    let mut migrated = 0_usize;

    for row in rows {
        let key: String = row.try_get("key")?;
        let stored: String = row.try_get("value")?;
        let plaintext = protector.unprotect(&stored)?;
        let rewritten = protector.protect(&plaintext)?;
        if rewritten != stored {
            sqlx::query("UPDATE settings SET value = ?1, updated_at = ?2 WHERE key = ?3")
                .bind(rewritten)
                .bind(&now)
                .bind(key)
                .execute(&mut *tx)
                .await?;
            migrated += 1;
        }
    }

    tx.commit().await?;
    Ok(migrated)
}

/// Load host Twitch credentials from SQLite.
pub async fn load_twitch_credentials(
    pool: &SqlitePool,
    protector: &dyn SecretProtector,
) -> Result<TwitchCredentials, DbError> {
    Ok(TwitchCredentials {
        client_id: get_raw(pool, setting_keys::TWITCH_CLIENT_ID, protector)
            .await?
            .unwrap_or_default(),
        client_secret: SecretString::new(
            get_raw(pool, setting_keys::TWITCH_CLIENT_SECRET, protector)
                .await?
                .unwrap_or_default(),
        ),
        refresh_token: SecretString::new(
            get_raw(pool, setting_keys::TWITCH_REFRESH_TOKEN, protector)
                .await?
                .unwrap_or_default(),
        ),
        broadcaster_id: get_raw(pool, setting_keys::TWITCH_BROADCASTER_ID, protector)
            .await?
            .unwrap_or_default(),
        channel_login: get_raw(pool, setting_keys::TWITCH_CHANNEL_LOGIN, protector)
            .await?
            .unwrap_or_default(),
    })
}

/// Atomically persist a rotated Twitch `refresh_token`.
pub async fn save_twitch_refresh_token(
    pool: &SqlitePool,
    new_refresh_token: &str,
    protector: &dyn SecretProtector,
) -> Result<(), DbError> {
    set_secret(pool, setting_keys::TWITCH_REFRESH_TOKEN, new_refresh_token, protector).await
}

/// Load optional separate Twitch Bot account credentials (for chat commands & replies).
pub async fn load_twitch_bot_credentials(
    pool: &SqlitePool,
    protector: &dyn SecretProtector,
) -> Result<TwitchCredentials, DbError> {
    Ok(TwitchCredentials {
        client_id: get_raw(pool, setting_keys::TWITCH_BOT_CLIENT_ID, protector)
            .await?
            .unwrap_or_default(),
        client_secret: SecretString::new(String::new()),
        refresh_token: SecretString::new(
            get_raw(pool, setting_keys::TWITCH_BOT_REFRESH_TOKEN, protector)
                .await?
                .unwrap_or_default(),
        ),
        broadcaster_id: get_raw(pool, setting_keys::TWITCH_BOT_USER_ID, protector)
            .await?
            .unwrap_or_default(),
        channel_login: get_raw(pool, setting_keys::TWITCH_BOT_LOGIN, protector)
            .await?
            .unwrap_or_default(),
    })
}

/// Atomically persist a rotated Twitch Bot account `refresh_token`.
pub async fn save_twitch_bot_refresh_token(
    pool: &SqlitePool,
    new_refresh_token: &str,
    protector: &dyn SecretProtector,
) -> Result<(), DbError> {
    set_secret(
        pool,
        setting_keys::TWITCH_BOT_REFRESH_TOKEN,
        new_refresh_token,
        protector,
    )
    .await
}

async fn load_playlist_targets_with_fallback(
    pool: &SqlitePool,
    protector: &dyn SecretProtector,
    list_key: &'static str,
    legacy_id_key: &'static str,
    legacy_name_key: &'static str,
) -> Result<Vec<PlaylistTarget>, DbError> {
    if let Some(raw) = get_raw(pool, list_key, protector).await? {
        if let Ok(list) = serde_json::from_str::<Vec<PlaylistTarget>>(&raw) {
            if !list.is_empty() {
                return Ok(list);
            }
        }
    }
    let legacy_id = get_raw(pool, legacy_id_key, protector)
        .await?
        .unwrap_or_default();
    if legacy_id.trim().is_empty() {
        return Ok(Vec::new());
    }
    let legacy_name = get_raw(pool, legacy_name_key, protector)
        .await?
        .unwrap_or_else(|| legacy_id.clone());
    Ok(vec![PlaylistTarget {
        playlist_id: legacy_id,
        playlist_name: legacy_name,
    }])
}

async fn load_twitch_reward_rules_with_fallback(
    pool: &SqlitePool,
    protector: &dyn SecretProtector,
    legacy_filter: &str,
    legacy_playlists: &[PlaylistTarget],
) -> Result<Vec<TwitchRewardRule>, DbError> {
    if let Some(raw) = get_raw(pool, setting_keys::TWITCH_REWARD_RULES, protector).await? {
        if let Ok(list) = serde_json::from_str::<Vec<TwitchRewardRule>>(&raw) {
            return Ok(list);
        }
    }
    if !legacy_filter.trim().is_empty() || !legacy_playlists.is_empty() {
        return Ok(vec![TwitchRewardRule {
            enabled: true,
            reward_filter: legacy_filter.trim().to_string(),
            reward_title: String::new(),
            playlists: legacy_playlists.to_vec(),
        }]);
    }
    Ok(Vec::new())
}

async fn load_twitch_command_rules_with_fallback(
    pool: &SqlitePool,
    protector: &dyn SecretProtector,
    legacy_command: &str,
    legacy_role: TwitchRolePolicy,
    legacy_playlists: &[PlaylistTarget],
) -> Result<Vec<TwitchCommandRule>, DbError> {
    if let Some(raw) = get_raw(pool, setting_keys::TWITCH_COMMAND_RULES, protector).await? {
        if let Ok(list) = serde_json::from_str::<Vec<TwitchCommandRule>>(&raw) {
            return Ok(list);
        }
    }
    if !legacy_playlists.is_empty() {
        return Ok(vec![TwitchCommandRule {
            enabled: true,
            command: legacy_command.trim().to_string(),
            role_policy: legacy_role,
            playlists: legacy_playlists.to_vec(),
        }]);
    }
    Ok(Vec::new())
}
