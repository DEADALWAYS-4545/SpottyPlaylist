use spotty_playlist::db::{cache_repo, history_repo, open_in_memory};
use spotty_playlist::pipeline::{check_duplicate, jaro_winkler, normalize_title_artist};
use spotty_playlist::types::{
    CachedPlaylist, CachedPlaylistItem, DuplicateReason, NewTrackHistory, SensitivityPreset,
    SpotifyAddState, SubmissionSource, SubmissionStatus, SubmitterPlatform, TrackMetadata,
};

fn track(id: &str, isrc: Option<&str>, title: &str, artist: &str) -> TrackMetadata {
    TrackMetadata {
        track_id: id.to_string(),
        track_uri: format!("spotify:track:{id}"),
        isrc: isrc.map(ToString::to_string),
        title: title.to_string(),
        primary_artist: artist.to_string(),
        all_artists: vec![artist.to_string()],
        album_name: "Album".to_string(),
        duration_ms: 200_000,
    }
}

#[test]
fn normalization_strips_edition_noise_but_keeps_live_and_remix() {
    let base = normalize_title_artist("Dreams", "Fleetwood Mac", SensitivityPreset::Balanced);
    let remaster = normalize_title_artist(
        "Dreams (2004 Remaster)",
        "Fleetwood Mac",
        SensitivityPreset::Balanced,
    );
    let deluxe = normalize_title_artist(
        "Dreams - Remastered 2018",
        "Fleetwood Mac",
        SensitivityPreset::Balanced,
    );
    let live = normalize_title_artist("Dreams (Live)", "Fleetwood Mac", SensitivityPreset::Balanced);

    assert_eq!(base, remaster);
    assert_eq!(base, deluxe);
    assert_ne!(base, live);
    assert!(jaro_winkler("dreams::fleetwood mac", "dreamz::fleetwood mac") > 0.92);
}

#[tokio::test]
async fn three_tier_dedup_checks_history_and_playlist_cache_per_playlist() {
    let pool = open_in_memory().await.unwrap();

    // Seed history with Track 1 in pl_rock.
    history_repo::insert_if_absent(
        &pool,
        &NewTrackHistory {
            discord_message_id: "1001".to_string(),
            discord_channel_id: "200".to_string(),
            discord_guild_id: Some("100".to_string()),
            discord_user_id: "300".to_string(),
            submitter_platform: SubmitterPlatform::Discord,
            submitter_name: "Tester".to_string(),
            approved_by_name: None,
            raw_url: "https://open.spotify.com/track/trackHist000000000001".to_string(),
            track_id: "trackHist000000000001".to_string(),
            track_uri: "spotify:track:trackHist000000000001".to_string(),
            isrc: Some("USRC10000001".to_string()),
            title: "Song One".to_string(),
            primary_artist: "Artist A".to_string(),
            all_artists: vec!["Artist A".to_string()],
            normalized_title_artist: normalize_title_artist(
                "Song One",
                "Artist A",
                SensitivityPreset::Balanced,
            ),
            album_name: "Single".to_string(),
            duration_ms: 180_000,
            target_playlist_id: "pl_rock".to_string(),
            target_playlist_name: "Rock".to_string(),
            matched_rule_id: None,
            matched_prefix: None,
            status: SubmissionStatus::Added,
            spotify_add_state: SpotifyAddState::Synced,
            source: SubmissionSource::Live,
            last_error: None,
            submitted_at: "2026-12-19T00:00:00Z".to_string(),
            resolved_at: Some("2026-12-19T00:00:01Z".to_string()),
        },
    )
    .await
    .unwrap();

    // Seed playlist_items_cache with a track added manually inside Spotify.
    cache_repo::upsert_playlists(
        &pool,
        &[CachedPlaylist {
            playlist_id: "pl_rock".to_string(),
            name: "Rock".to_string(),
            description: String::new(),
            is_public: false,
            item_count: 1,
            snapshot_id: None,
            last_synced_at: "2026-12-19T00:00:00Z".to_string(),
        }],
    )
    .await
    .unwrap();
    cache_repo::replace_playlist_items(
        &pool,
        "pl_rock",
        &[CachedPlaylistItem {
            playlist_id: "pl_rock".to_string(),
            track_id: "trackCache00000000002".to_string(),
            isrc: Some("USRC20000002".to_string()),
            title: "Manual Add".to_string(),
            primary_artist: "Band B".to_string(),
            normalized_title_artist: normalize_title_artist(
                "Manual Add",
                "Band B",
                SensitivityPreset::Balanced,
            ),
            added_at: None,
            synced_at: "2026-12-19T00:00:00Z".to_string(),
        }],
    )
    .await
    .unwrap();

    // Tier 1: exact track_id hit in track_history
    let hit1 = check_duplicate(
        &pool,
        "pl_rock",
        &track("trackHist000000000001", None, "Different", "Other"),
        SensitivityPreset::Strict,
        true,
        0.92,
    )
    .await
    .unwrap()
    .expect("Tier 1 hit expected");
    assert_eq!(hit1.reason, DuplicateReason::ExactTrackId);
    assert!(hit1.matched_history_id.is_some());

    // Tier 2: ISRC hit against playlist_items_cache
    let hit2 = check_duplicate(
        &pool,
        "pl_rock",
        &track("brandNewId00000000003", Some("usrc20000002"), "Deluxe Title", "Band B"),
        SensitivityPreset::Balanced,
        true,
        0.92,
    )
    .await
    .unwrap()
    .expect("Tier 2 cache ISRC hit expected");
    assert_eq!(hit2.reason, DuplicateReason::IsrcMatch);
    assert!(hit2.matched_history_id.is_none());

    // Tier 3: missing ISRC gracefully falls back to normalized title + artist in BALANCED
    let hit3 = check_duplicate(
        &pool,
        "pl_rock",
        &track(
            "brandNewId00000000004",
            None,
            "Song One (Remastered 2024)",
            "Artist A",
        ),
        SensitivityPreset::Balanced,
        true,
        0.92,
    )
    .await
    .unwrap()
    .expect("Tier 3 normalized hit expected");
    assert_eq!(hit3.reason, DuplicateReason::TitleArtistMatch);

    // STRICT disables Tier 3.
    let strict_miss = check_duplicate(
        &pool,
        "pl_rock",
        &track(
            "brandNewId00000000004",
            None,
            "Song One (Remastered 2024)",
            "Artist A",
        ),
        SensitivityPreset::Strict,
        true,
        0.92,
    )
    .await
    .unwrap();
    assert!(strict_miss.is_none());

    // Different playlist is unaffected (strictly per-playlist dedup).
    let other_pl = check_duplicate(
        &pool,
        "pl_chill",
        &track("trackHist000000000001", Some("USRC10000001"), "Song One", "Artist A"),
        SensitivityPreset::Lenient,
        true,
        0.92,
    )
    .await
    .unwrap();
    assert!(other_pl.is_none());

    // LENIENT fuzzy match catches minor typo.
    let fuzzy = check_duplicate(
        &pool,
        "pl_rock",
        &track("brandNewId00000000005", None, "Manual Ad", "Band B"),
        SensitivityPreset::Lenient,
        true,
        0.90,
    )
    .await
    .unwrap()
    .expect("LENIENT fuzzy hit expected");
    assert_eq!(fuzzy.reason, DuplicateReason::TitleArtistMatch);
}
