use std::collections::BTreeMap;

use spotty_playlist::config::{render_template, template_defaults};
use spotty_playlist::export::{
    build_config_backup, format_history_csv, format_history_json, parse_config_backup,
};
use spotty_playlist::types::{
    DuplicateReason, PendingApprovalView, QueueState, RoutingMode, RoutingRule, SpotifyAddState,
    SubmissionSource, SubmissionStatus, SubmitterPlatform, TrackHistoryEntry, UiTheme,
};
use spotty_playlist::ui::state::{sample_template_context, UiState};

fn sample_history_row() -> TrackHistoryEntry {
    TrackHistoryEntry {
        id: 1,
        discord_message_id: "123456789".to_string(),
        discord_channel_id: "234567890".to_string(),
        discord_guild_id: Some("345678901".to_string()),
        discord_user_id: "456789012".to_string(),
        submitter_platform: SubmitterPlatform::Discord,
        submitter_name: "Alex".to_string(),
        approved_by_name: Some("ModBob".to_string()),
        raw_url: "https://open.spotify.com/track/4iV5W9uYEdYUVa79Axb7Rh".to_string(),
        track_id: "4iV5W9uYEdYUVa79Axb7Rh".to_string(),
        track_uri: "spotify:track:4iV5W9uYEdYUVa79Axb7Rh".to_string(),
        isrc: Some("USRC17607839".to_string()),
        title: "Dreams, \"Live\"".to_string(),
        primary_artist: "Fleetwood Mac".to_string(),
        all_artists: vec!["Fleetwood Mac".to_string()],
        normalized_title_artist: "dreams live::fleetwood mac".to_string(),
        album_name: "Rumours".to_string(),
        duration_ms: 257_800,
        target_playlist_id: "pl_rock".to_string(),
        target_playlist_name: "Community Rock".to_string(),
        matched_rule_id: Some(1),
        matched_prefix: Some("!rock".to_string()),
        status: SubmissionStatus::Added,
        spotify_add_state: SpotifyAddState::Synced,
        source: SubmissionSource::Live,
        last_error: None,
        submitted_at: "2026-12-19T02:00:00Z".to_string(),
        resolved_at: Some("2026-12-19T02:00:01Z".to_string()),
    }
}

#[test]
fn csv_and_json_history_exports_format_cleanly() {
    let rows = vec![sample_history_row()];

    let csv_out = format_history_csv(&rows).expect("format csv");
    assert!(csv_out.starts_with("id,submitted_at,resolved_at,title,"));
    // Ensures commas and double quotes in titles are properly RFC-4180 escaped.
    assert!(csv_out.contains("\"Dreams, \"\"Live\"\"\""));
    assert!(csv_out.contains("USRC17607839"));
    assert!(csv_out.contains("ADDED,SYNCED,LIVE"));
    assert!(csv_out.contains("DISCORD,Alex,ModBob"));

    let json_out = format_history_json(&rows).expect("format json");
    let parsed: Vec<TrackHistoryEntry> = serde_json::from_str(&json_out).expect("parse json back");
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].track_id, "4iV5W9uYEdYUVa79Axb7Rh");
}

#[test]
fn config_backup_roundtrip_and_version_validation() {
    let mut settings = BTreeMap::new();
    settings.insert("dedup.sensitivity".to_string(), "BALANCED".to_string());

    let rules = vec![RoutingRule {
        id: 1,
        discord_guild_id: Some("100".to_string()),
        discord_channel_id: "200".to_string(),
        discord_channel_name: "music".to_string(),
        rule_mode: RoutingMode::Prefix,
        prefix: Some("!rock".to_string()),
        is_fallback: false,
        target_playlist_id: "pl_rock".to_string(),
        target_playlist_name: "Rock".to_string(),
        priority: 10,
        enabled: true,
        created_at: "2026-12-19T00:00:00Z".to_string(),
        updated_at: "2026-12-19T00:00:00Z".to_string(),
    }];

    let bundle = build_config_backup(settings, &rules, false);
    let json = serde_json::to_string_pretty(&bundle).unwrap();
    let parsed = parse_config_backup(&json).expect("valid backup");
    assert!(!parsed.includes_secrets);
    assert_eq!(parsed.routing_rules.len(), 1);
    assert_eq!(parsed.routing_rules[0].prefix.as_deref(), Some("!rock"));

    // Invalid format string rejected.
    let bad = json.replace("community-playlist-manager-backup", "wrong-format");
    assert!(parse_config_backup(&bad).is_err());
}

#[test]
fn ui_state_high_contrast_toggle_filters_and_template_preview() {
    let mut state = UiState::default();
    state.settings.ui_theme = UiTheme::Light;
    state.toggle_high_contrast();
    assert_eq!(state.settings.ui_theme, UiTheme::HighContrast);
    state.toggle_high_contrast();
    assert_eq!(state.settings.ui_theme, UiTheme::Light);

    state.pending_approvals = vec![
        PendingApprovalView {
            approval_id: 1,
            history_id: 10,
            target_playlist_id: "pl_a".to_string(),
            target_playlist_name: "A".to_string(),
            duplicate_reason: DuplicateReason::IsrcMatch,
            matched_history_id: None,
            matched_track_id: "t1".to_string(),
            matched_isrc: Some("US1".to_string()),
            matched_title: "Song".to_string(),
            matched_artist: "Art".to_string(),
            similarity_score: Some(1.0),
            discord_prompt_channel_id: None,
            discord_prompt_message_id: None,
            queue_state: QueueState::Pending,
            created_at: "2026-12-19T00:00:00Z".to_string(),
            submitted_track_id: "t2".to_string(),
            submitted_track_uri: "spotify:track:t2".to_string(),
            submitted_isrc: Some("US1".to_string()),
            submitted_title: "Song".to_string(),
            submitted_primary_artist: "Art".to_string(),
            submitted_album_name: "Alb".to_string(),
            submitted_duration_ms: 180_000,
            source: SubmissionSource::Live,
            discord_channel_id: "200".to_string(),
            submitter_platform: SubmitterPlatform::Discord,
            submitter_name: "Alex".to_string(),
            submitted_at: "2026-12-19T00:00:00Z".to_string(),
        },
        PendingApprovalView {
            approval_id: 2,
            history_id: 11,
            target_playlist_id: "pl_b".to_string(),
            target_playlist_name: "B".to_string(),
            duplicate_reason: DuplicateReason::ExactTrackId,
            matched_history_id: Some(1),
            matched_track_id: "t3".to_string(),
            matched_isrc: None,
            matched_title: "Other".to_string(),
            matched_artist: "Band".to_string(),
            similarity_score: Some(1.0),
            discord_prompt_channel_id: None,
            discord_prompt_message_id: None,
            queue_state: QueueState::Pending,
            created_at: "2026-12-19T00:00:00Z".to_string(),
            submitted_track_id: "t3".to_string(),
            submitted_track_uri: "spotify:track:t3".to_string(),
            submitted_isrc: None,
            submitted_title: "Other".to_string(),
            submitted_primary_artist: "Band".to_string(),
            submitted_album_name: "Alb".to_string(),
            submitted_duration_ms: 180_000,
            source: SubmissionSource::Catchup,
            discord_channel_id: "200".to_string(),
            submitter_platform: SubmitterPlatform::TwitchChannelPoints,
            submitter_name: "Viewer99".to_string(),
            submitted_at: "2026-12-19T00:00:00Z".to_string(),
        },
    ];
    state.approval_reason_filter = Some(DuplicateReason::IsrcMatch);
    assert_eq!(state.filtered_approvals().len(), 1);
    assert_eq!(state.filtered_approvals()[0].approval_id, 1);

    let preview = render_template(template_defaults::TRACK_ADDED, &sample_template_context());
    assert!(preview.contains("Dreams"));
    assert!(preview.contains("Fleetwood Mac"));
    assert!(preview.contains("Community Rock"));
}
