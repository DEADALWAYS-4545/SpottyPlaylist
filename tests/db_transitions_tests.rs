use spotty_playlist::config::PlaintextProtector;
use spotty_playlist::db::approval_repo::{self, NewApprovalEntry};
use spotty_playlist::db::{
    cache_repo, history_repo, open_in_memory, routing_repo, settings_repo, sync_repo,
};
use spotty_playlist::error::DbError;
use spotty_playlist::types::{
    setting_keys, BootstrapPolicy, CachedPlaylist, CachedPlaylistItem, DuplicateReason,
    NewRoutingRule, NewTrackHistory, QueueState, ResolvedByType, RoutingMode, SpotifyAddState,
    SubmissionSource, SubmissionStatus, SubmitterPlatform,
};

#[tokio::test]
async fn settings_secrets_and_defaults_roundtrip() {
    let pool = open_in_memory().await.expect("open in-memory db");
    let protector = PlaintextProtector;

    assert_eq!(
        settings_repo::get_bootstrap_policy(&pool).await.unwrap(),
        BootstrapPolicy::StartFromNow
    );

    settings_repo::set_plain(&pool, setting_keys::SPOTIFY_CLIENT_ID, "cid_123")
        .await
        .unwrap();
    settings_repo::set_secret(
        &pool,
        setting_keys::SPOTIFY_CLIENT_SECRET,
        "super_secret",
        &protector,
    )
    .await
    .unwrap();
    settings_repo::set_secret(
        &pool,
        setting_keys::SPOTIFY_REFRESH_TOKEN,
        "rt_initial",
        &protector,
    )
    .await
    .unwrap();

    // Non-secret export must exclude secret keys.
    let exported = settings_repo::export_settings(&pool, false, &protector)
        .await
        .unwrap();
    assert_eq!(exported.get(setting_keys::SPOTIFY_CLIENT_ID).map(String::as_str), Some("cid_123"));
    assert!(!exported.contains_key(setting_keys::SPOTIFY_CLIENT_SECRET));
    assert!(!exported.contains_key(setting_keys::SPOTIFY_REFRESH_TOKEN));

    // Secret Debug output must always be redacted.
    let creds = settings_repo::load_spotify_credentials(&pool, &protector)
        .await
        .unwrap();
    assert!(creds.is_complete());
    let debug_str = format!("{creds:?}");
    assert!(!debug_str.contains("super_secret"));
    assert!(!debug_str.contains("rt_initial"));
    assert!(debug_str.contains("[REDACTED]"));

    // Rotate refresh_token cleanly.
    settings_repo::save_spotify_refresh_token(&pool, "rt_rotated", &protector)
        .await
        .unwrap();
    let updated = settings_repo::load_spotify_credentials(&pool, &protector)
        .await
        .unwrap();
    assert_eq!(updated.refresh_token.expose(), "rt_rotated");
}

#[tokio::test]
async fn routing_rules_and_numeric_snowflake_cursor() {
    let pool = open_in_memory().await.expect("open in-memory db");

    let rule_id = routing_repo::insert_rule(
        &pool,
        &NewRoutingRule {
            discord_guild_id: Some("100000000000000001".to_string()),
            discord_channel_id: "200000000000000002".to_string(),
            discord_channel_name: "music-drops".to_string(),
            rule_mode: RoutingMode::Prefix,
            prefix: Some("!rock".to_string()),
            is_fallback: false,
            target_playlist_id: "pl_rock".to_string(),
            target_playlist_name: "Community Rock".to_string(),
            priority: 10,
            enabled: true,
        },
    )
    .await
    .unwrap();
    assert!(rule_id > 0);

    let rules = routing_repo::list_enabled_for_channel(&pool, "200000000000000002")
        .await
        .unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].rule_mode, RoutingMode::Prefix);

    // Verify numeric u64 comparison ("1000" > "999", unlike lexicographic strings).
    assert!(sync_repo::advance_cursor(
        &pool,
        "200000000000000002",
        Some("100000000000000001"),
        "music-drops",
        "999",
        true
    )
    .await
    .unwrap());

    assert!(sync_repo::advance_cursor(
        &pool,
        "200000000000000002",
        None,
        "music-drops",
        "1000",
        false
    )
    .await
    .unwrap());

    assert!(!sync_repo::advance_cursor(
        &pool,
        "200000000000000002",
        None,
        "music-drops",
        "999",
        false
    )
    .await
    .unwrap());

    let state = sync_repo::get_channel_state(&pool, "200000000000000002")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(state.last_processed_message_id.as_deref(), Some("1000"));
}

#[tokio::test]
async fn history_idempotency_and_atomic_approval_resolution() {
    let pool = open_in_memory().await.expect("open in-memory db");

    let entry = NewTrackHistory {
        discord_message_id: "555555555555555555".to_string(),
        discord_channel_id: "200000000000000002".to_string(),
        discord_guild_id: Some("100000000000000001".to_string()),
        discord_user_id: "999999999999999999".to_string(),
        submitter_platform: SubmitterPlatform::Discord,
        submitter_name: "Alice".to_string(),
        approved_by_name: None,
        raw_url: "https://open.spotify.com/track/4iV5W9uYEdYUVa79Axb7Rh".to_string(),
        track_id: "4iV5W9uYEdYUVa79Axb7Rh".to_string(),
        track_uri: "spotify:track:4iV5W9uYEdYUVa79Axb7Rh".to_string(),
        isrc: Some("USRC17607839".to_string()),
        title: "Dreams".to_string(),
        primary_artist: "Fleetwood Mac".to_string(),
        all_artists: vec!["Fleetwood Mac".to_string()],
        normalized_title_artist: "dreams::fleetwood mac".to_string(),
        album_name: "Rumours".to_string(),
        duration_ms: 257_800,
        target_playlist_id: "pl_rock".to_string(),
        target_playlist_name: "Community Rock".to_string(),
        matched_rule_id: None,
        matched_prefix: Some("!rock".to_string()),
        status: SubmissionStatus::PendingApproval,
        spotify_add_state: SpotifyAddState::NotAttempted,
        source: SubmissionSource::Live,
        last_error: None,
        submitted_at: "2026-12-19T00:00:00Z".to_string(),
        resolved_at: None,
    };

    let history_id = history_repo::insert_if_absent(&pool, &entry)
        .await
        .unwrap()
        .expect("first insert should succeed");
    // Re-inserting same (message_id, track_id, target_playlist_id) must be ignored.
    assert!(history_repo::insert_if_absent(&pool, &entry).await.unwrap().is_none());

    let approval_id = approval_repo::enqueue_pending(
        &pool,
        &NewApprovalEntry {
            history_id,
            target_playlist_id: "pl_rock".to_string(),
            duplicate_reason: DuplicateReason::IsrcMatch,
            matched_history_id: None,
            matched_track_id: "otherTrackId1234567890".to_string(),
            matched_isrc: Some("USRC17607839".to_string()),
            matched_title: "Dreams (Remastered)".to_string(),
            matched_artist: "Fleetwood Mac".to_string(),
            similarity_score: Some(1.0),
        },
    )
    .await
    .unwrap();

    assert_eq!(approval_repo::count_pending(&pool).await.unwrap(), 1);

    // First actor wins (UI approval).
    let resolved = approval_repo::resolve_approval_atomic(
        &pool,
        approval_id,
        true,
        ResolvedByType::LocalUi,
        None,
        Some("Approved live version"),
    )
    .await
    .unwrap();
    assert_eq!(resolved.queue_state, QueueState::Approved);
    assert_eq!(resolved.track_uri, "spotify:track:4iV5W9uYEdYUVa79Axb7Rh");

    // Second actor (simultaneous Discord button click) must receive AlreadyResolved.
    let err = approval_repo::resolve_approval_atomic(
        &pool,
        approval_id,
        false,
        ResolvedByType::DiscordButton,
        Some("888888888888888888"),
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, DbError::AlreadyResolved(id) if id == approval_id));

    let hist = history_repo::get_by_id(&pool, history_id).await.unwrap().unwrap();
    assert_eq!(hist.status, SubmissionStatus::Added);
    assert_eq!(hist.spotify_add_state, SpotifyAddState::Queued);
    assert_eq!(approval_repo::count_pending(&pool).await.unwrap(), 0);
}

#[tokio::test]
async fn playlist_items_cache_supports_dedup_lookups() {
    let pool = open_in_memory().await.expect("open in-memory db");

    cache_repo::upsert_playlists(
        &pool,
        &[CachedPlaylist {
            playlist_id: "pl_1".to_string(),
            name: "Mix".to_string(),
            description: String::new(),
            is_public: false,
            item_count: 1,
            snapshot_id: Some("snap_1".to_string()),
            last_synced_at: "2026-12-19T00:00:00Z".to_string(),
        }],
    )
    .await
    .unwrap();

    cache_repo::replace_playlist_items(
        &pool,
        "pl_1",
        &[CachedPlaylistItem {
            playlist_id: "pl_1".to_string(),
            track_id: "4iV5W9uYEdYUVa79Axb7Rh".to_string(),
            isrc: Some("USRC17607839".to_string()),
            title: "Dreams".to_string(),
            primary_artist: "Fleetwood Mac".to_string(),
            normalized_title_artist: "dreams::fleetwood mac".to_string(),
            added_at: Some("2026-01-01T00:00:00Z".to_string()),
            synced_at: "2026-12-19T00:00:00Z".to_string(),
        }],
    )
    .await
    .unwrap();

    assert!(cache_repo::find_item_by_track_id(&pool, "pl_1", "4iV5W9uYEdYUVa79Axb7Rh")
        .await
        .unwrap()
        .is_some());
    assert!(cache_repo::find_item_by_isrc(&pool, "pl_1", "usrc17607839")
        .await
        .unwrap()
        .is_some());
    assert!(cache_repo::find_item_by_normalized_key(&pool, "pl_1", "dreams::fleetwood mac")
        .await
        .unwrap()
        .is_some());
    // Scoped per playlist — must not leak to another playlist.
    assert!(cache_repo::find_item_by_track_id(&pool, "pl_other", "4iV5W9uYEdYUVa79Axb7Rh")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn repairs_crlf_lf_migration_checksum_but_rejects_tampered_checksum() {
    use sha2::{Digest, Sha384};
    use spotty_playlist::db::repair_line_ending_migration_checksums;

    let pool = open_in_memory().await.expect("open in-memory db");
    let migrator = sqlx::migrate!("./migrations");

    let first = migrator.iter().next().expect("at least one migration");
    let lf_sql = first.sql.replace("\r\n", "\n");
    let crlf_sql = lf_sql.replace('\n', "\r\n");
    let crlf_hash = Sha384::digest(crlf_sql.as_bytes());
    let lf_hash = Sha384::digest(lf_sql.as_bytes());

    // Sanity check: sqlx::migrate! matches SHA-384 of the exact migration SQL bytes.
    assert!(
        first.checksum.as_ref() == lf_hash.as_slice()
            || first.checksum.as_ref() == crlf_hash.as_slice()
    );

    // Simulate a database originally migrated with the opposite line ending.
    let opposite_hash = if first.checksum.as_ref() == lf_hash.as_slice() {
        crlf_hash.as_slice()
    } else {
        lf_hash.as_slice()
    };
    sqlx::query("UPDATE _sqlx_migrations SET checksum = ? WHERE version = ?")
        .bind(opposite_hash)
        .bind(first.version)
        .execute(&pool)
        .await
        .unwrap();

    // Self-heal must repair it cleanly and let migrator.run succeed.
    let repaired = repair_line_ending_migration_checksums(&pool, &migrator)
        .await
        .unwrap();
    assert_eq!(repaired, 1);
    migrator.run(&pool).await.expect("migrator succeeds after repair");

    // Genuine mismatch (tampered checksum) must NOT be rewritten and must still fail.
    let bogus = vec![0xAA_u8; 48];
    sqlx::query("UPDATE _sqlx_migrations SET checksum = ? WHERE version = ?")
        .bind(bogus.as_slice())
        .bind(first.version)
        .execute(&pool)
        .await
        .unwrap();

    let repaired_bogus = repair_line_ending_migration_checksums(&pool, &migrator)
        .await
        .unwrap();
    assert_eq!(repaired_bogus, 0);
    assert!(migrator.run(&pool).await.is_err());
}
