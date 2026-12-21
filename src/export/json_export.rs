use std::collections::BTreeMap;
use std::path::Path;

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::types::{NewRoutingRule, RoutingRule, TrackHistoryEntry};

pub const BACKUP_FORMAT_ID: &str = "community-playlist-manager-backup";
pub const BACKUP_SCHEMA_VERSION: u32 = 1;

/// Versioned configuration & routing rules backup bundle (`docs/DATA_MODEL.md` §4).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigBackup {
    pub format: String,
    pub schema_version: u32,
    pub exported_at: String,
    pub includes_secrets: bool,
    pub settings: BTreeMap<String, String>,
    pub routing_rules: Vec<NewRoutingRule>,
}

/// Format track history rows as pretty-printed JSON.
pub fn format_history_json(rows: &[TrackHistoryEntry]) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(rows)
}

/// Write formatted track history JSON to disk.
pub fn write_history_json(path: &Path, rows: &[TrackHistoryEntry]) -> Result<usize, String> {
    let text = format_history_json(rows).map_err(|e| e.to_string())?;
    std::fs::write(path, text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(rows.len())
}

/// Construct a versioned [`ConfigBackup`] bundle from exported settings and routing rules.
pub fn build_config_backup(
    settings: BTreeMap<String, String>,
    rules: &[RoutingRule],
    includes_secrets: bool,
) -> ConfigBackup {
    let routing_rules = rules
        .iter()
        .map(|r| NewRoutingRule {
            discord_guild_id: r.discord_guild_id.clone(),
            discord_channel_id: r.discord_channel_id.clone(),
            discord_channel_name: r.discord_channel_name.clone(),
            rule_mode: r.rule_mode,
            prefix: r.prefix.clone(),
            is_fallback: r.is_fallback,
            target_playlist_id: r.target_playlist_id.clone(),
            target_playlist_name: r.target_playlist_name.clone(),
            priority: r.priority,
            enabled: r.enabled,
        })
        .collect();

    ConfigBackup {
        format: BACKUP_FORMAT_ID.to_string(),
        schema_version: BACKUP_SCHEMA_VERSION,
        exported_at: Utc::now().to_rfc3339(),
        includes_secrets,
        settings,
        routing_rules,
    }
}

/// Write a [`ConfigBackup`] JSON file to disk.
pub fn write_config_backup(path: &Path, backup: &ConfigBackup) -> Result<usize, String> {
    let text = serde_json::to_string_pretty(backup).map_err(|e| e.to_string())?;
    std::fs::write(path, text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(backup.routing_rules.len())
}

/// Parse and validate a [`ConfigBackup`] JSON string.
pub fn parse_config_backup(json_text: &str) -> Result<ConfigBackup, String> {
    let backup: ConfigBackup = serde_json::from_str(json_text).map_err(|e| e.to_string())?;
    if backup.format != BACKUP_FORMAT_ID {
        return Err(format!(
            "unrecognized backup format '{}' (expected '{BACKUP_FORMAT_ID}')",
            backup.format
        ));
    }
    if backup.schema_version != BACKUP_SCHEMA_VERSION {
        return Err(format!(
            "unsupported backup schema version {} (expected {BACKUP_SCHEMA_VERSION})",
            backup.schema_version
        ));
    }
    Ok(backup)
}
