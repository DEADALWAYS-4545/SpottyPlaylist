use std::path::Path;

use crate::types::TrackHistoryEntry;

/// Format track history rows as RFC-4180 CSV text.
///
/// Pure function suitable for unit testing without touching the filesystem.
pub fn format_history_csv(rows: &[TrackHistoryEntry]) -> Result<String, csv::Error> {
    let mut writer = csv::Writer::from_writer(Vec::new());
    writer.write_record([
        "id",
        "submitted_at",
        "resolved_at",
        "title",
        "primary_artist",
        "all_artists",
        "album_name",
        "duration_ms",
        "track_id",
        "track_uri",
        "isrc",
        "target_playlist_id",
        "target_playlist_name",
        "matched_prefix",
        "status",
        "spotify_add_state",
        "source",
        "discord_channel_id",
        "discord_message_id",
        "discord_user_id",
        "submitter_platform",
        "submitter_name",
        "approved_by_name",
        "last_error",
    ])?;

    for row in rows {
        writer.write_record([
            row.id.to_string(),
            row.submitted_at.clone(),
            row.resolved_at.clone().unwrap_or_default(),
            row.title.clone(),
            row.primary_artist.clone(),
            row.all_artists.join(", "),
            row.album_name.clone(),
            row.duration_ms.to_string(),
            row.track_id.clone(),
            row.track_uri.clone(),
            row.isrc.clone().unwrap_or_default(),
            row.target_playlist_id.clone(),
            row.target_playlist_name.clone(),
            row.matched_prefix.clone().unwrap_or_default(),
            row.status.as_str().to_string(),
            row.spotify_add_state.as_str().to_string(),
            row.source.as_str().to_string(),
            row.discord_channel_id.clone(),
            row.discord_message_id.clone(),
            row.discord_user_id.clone(),
            row.submitter_platform.as_str().to_string(),
            row.submitter_name.clone(),
            row.approved_by_name.clone().unwrap_or_default(),
            row.last_error.clone().unwrap_or_default(),
        ])?;
    }

    let bytes = writer
        .into_inner()
        .map_err(|e| csv::Error::from(e.into_error()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Write formatted track history CSV to disk.
pub fn write_history_csv(path: &Path, rows: &[TrackHistoryEntry]) -> Result<usize, String> {
    let text = format_history_csv(rows).map_err(|e| e.to_string())?;
    std::fs::write(path, text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(rows.len())
}
