use sha2::{Digest, Sha256};

use spotty_playlist::config::PlaintextProtector;
use spotty_playlist::db::{approval_repo, history_repo, open_in_memory, settings_repo};
use spotty_playlist::twitch::{
    build_authorize_url, is_safe_twitch_url, matches_chat_command, parse_custom_rewards_json,
    parse_device_poll_error, parse_eventsub_message, parse_irc_privmsg,
    parse_oauth_callback_request, pkce_challenge_s256, resolve_client_id, reward_matches_filter,
    role_allowed, EventSubMessage, TwitchDevicePollResult, DEFAULT_TWITCH_CLIENT_ID,
    TWITCH_AUTHORIZE_URL, TWITCH_CALLBACK_PATH, TWITCH_REDIRECT_URI,
};
use spotty_playlist::types::{
    setting_keys, DuplicateReason, NewTrackHistory, PlaylistTarget, ResolvedByType, SecretString,
    SpotifyAddState, SubmissionSource, SubmissionStatus, SubmitterPlatform, TwitchCredentials,
    TwitchRolePolicy,
};
use spotty_playlist::updater::{
    is_newer_version, parse_github_releases_list, parse_update_manifest,
    resolve_manifest_url, resolve_manifest_url_for_channel, verify_sha256,
    DEFAULT_UPDATER_MANIFEST_URL, DEFAULT_UPDATER_RELEASES_LIST_URL,
};

#[test]
fn twitch_irc_parsing_commands_and_role_policy() {
    let raw = "@badge-info=subscriber/12;badges=vip/1,subscriber/12;display-name=CoolViewer;id=abc-123;mod=0;subscriber=1;user-id=4242 :coolviewer!coolviewer@coolviewer.tmi.twitch.tv PRIVMSG #mychannel :!SR https://open.spotify.com/track/4iV5W9uYEdYUVa79Axb7Rh\r\n";
    let msg = parse_irc_privmsg(raw).expect("valid PRIVMSG");
    assert_eq!(msg.id, "abc-123");
    assert_eq!(msg.user_id, "4242");
    assert_eq!(msg.display_name, "CoolViewer");
    assert!(msg.is_vip);
    assert!(msg.is_sub);
    assert!(!msg.is_mod);
    assert!(!msg.is_broadcaster);

    assert_eq!(
        matches_chat_command(&msg.text, "!sr"),
        Some("https://open.spotify.com/track/4iV5W9uYEdYUVa79Axb7Rh".to_string())
    );
    assert_eq!(matches_chat_command("!srx track", "!sr"), None);

    assert!(role_allowed(&msg, TwitchRolePolicy::Everyone));
    assert!(role_allowed(&msg, TwitchRolePolicy::Subscribers));
    assert!(role_allowed(&msg, TwitchRolePolicy::Vips));
    assert!(!role_allowed(&msg, TwitchRolePolicy::Moderators));
    assert!(!role_allowed(&msg, TwitchRolePolicy::Broadcaster));
}

#[test]
fn twitch_eventsub_parsing_and_reward_filter() {
    let welcome = r#"{
        "metadata": { "message_type": "session_welcome" },
        "payload": { "session": { "id": "sess_999" } }
    }"#;
    assert_eq!(
        parse_eventsub_message(welcome).unwrap(),
        EventSubMessage::Welcome {
            session_id: "sess_999".to_string()
        }
    );

    let redemption_json = r#"{
        "metadata": {
            "message_type": "notification",
            "subscription_type": "channel.channel_points_custom_reward_redemption.add"
        },
        "payload": {
            "event": {
                "id": "red_1",
                "user_id": "u_7",
                "user_login": "listener",
                "user_name": "ListenerPro",
                "user_input": "https://open.spotify.com/track/4iV5W9uYEdYUVa79Axb7Rh",
                "redeemed_at": "2026-12-20T12:00:00Z",
                "reward": {
                    "id": "rew_abc",
                    "title": "Add Song to Playlist"
                }
            }
        }
    }"#;
    let EventSubMessage::Redemption(ev) = parse_eventsub_message(redemption_json).unwrap() else {
        panic!("expected Redemption event");
    };
    assert_eq!(ev.user_name, "ListenerPro");
    assert_eq!(ev.reward_id, "rew_abc");
    assert!(reward_matches_filter(&ev, ""));
    assert!(reward_matches_filter(&ev, "rew_abc"));
    assert!(reward_matches_filter(&ev, "add song to playlist"));
    assert!(!reward_matches_filter(&ev, "Hydrate"));
}

#[test]
fn updater_semver_manifests_and_sha256_verification() {
    assert!(is_newer_version("0.1.0", "0.2.0"));
    assert!(is_newer_version("0.1.0", "0.2.0-beta.1"));
    assert!(is_newer_version("0.2.0-beta.1", "0.2.0-beta.2"));
    assert!(is_newer_version("0.2.0-beta.2", "0.2.0"));
    assert!(!is_newer_version("0.2.0", "0.2.0-beta.1"));
    assert_eq!(resolve_manifest_url(""), DEFAULT_UPDATER_MANIFEST_URL);
    assert_eq!(
        resolve_manifest_url_for_channel("", false),
        DEFAULT_UPDATER_MANIFEST_URL
    );
    assert_eq!(
        resolve_manifest_url_for_channel("", true),
        DEFAULT_UPDATER_RELEASES_LIST_URL
    );
    assert_eq!(
        resolve_manifest_url("  https://custom.example/update.json "),
        "https://custom.example/update.json"
    );
    assert!(is_newer_version("0.1.0", "v1.0.0"));
    assert!(!is_newer_version("0.2.0", "0.2.0"));
    assert!(!is_newer_version("1.0.0", "0.9.9"));

    let custom = r#"{
        "version": "v0.3.0",
        "notes": "Added Twitch support",
        "download_url": "https://example.com/SpottyPlaylist-Setup-0.3.0.exe",
        "sha256": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
    }"#;
    let u1 = parse_update_manifest(custom).expect("custom manifest");
    assert_eq!(u1.version, "0.3.0");
    assert_eq!(u1.sha256.as_deref(), Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));

    let sample_bytes = b"spotty-update-payload";
    let digest = hex::encode(Sha256::digest(sample_bytes));
    assert!(verify_sha256(sample_bytes, &digest).is_ok());
    assert!(verify_sha256(b"tampered", &digest).is_err());

    let gh = format!(
        r#"{{
            "tag_name": "v0.4.0",
            "body": "Release notes\nSHA256: {digest}",
            "published_at": "2026-12-20T00:00:00Z",
            "assets": [
                {{ "name": "notes.txt", "browser_download_url": "https://github.com/o/r/notes.txt" }},
                {{ "name": "SpottyPlaylist-Setup-0.4.0.exe", "browser_download_url": "https://github.com/o/r/SpottyPlaylist-Setup-0.4.0.exe" }}
            ]
        }}"#
    );
    let u2 = parse_update_manifest(&gh).expect("github manifest");
    assert_eq!(u2.version, "0.4.0");
    assert!(u2.download_url.ends_with("SpottyPlaylist-Setup-0.4.0.exe"));
    assert_eq!(u2.sha256.as_deref(), Some(digest.as_str()));

    let releases_list = r#"[
        {
            "tag_name": "v0.3.0-draft",
            "draft": true,
            "prerelease": true,
            "body": "Draft",
            "assets": [{ "name": "SpottyPlaylist-Setup-0.3.0.exe", "browser_download_url": "https://github.com/o/r/draft.exe" }]
        },
        {
            "tag_name": "v0.2.0-beta.1",
            "draft": false,
            "prerelease": true,
            "body": "Beta build",
            "assets": [{ "name": "SpottyPlaylist-Setup-0.2.0-beta.1.exe", "browser_download_url": "https://github.com/o/r/beta.exe" }]
        },
        {
            "tag_name": "v0.1.5",
            "draft": false,
            "prerelease": false,
            "body": "Stable build",
            "assets": [{ "name": "SpottyPlaylist-Setup-0.1.5.exe", "browser_download_url": "https://github.com/o/r/stable.exe" }]
        }
    ]"#;
    let stable_only = parse_github_releases_list(releases_list, false)
        .unwrap()
        .expect("stable release");
    assert_eq!(stable_only.version, "0.1.5");
    let with_beta = parse_github_releases_list(releases_list, true)
        .unwrap()
        .expect("beta release");
    assert_eq!(with_beta.version, "0.2.0-beta.1");
}

#[tokio::test]
async fn resolve_approval_named_persists_submitter_and_approver_names() {
    let pool = open_in_memory().await.unwrap();
    let hid = history_repo::insert_if_absent(
        &pool,
        &NewTrackHistory {
            discord_message_id: "777".to_string(),
            discord_channel_id: "888".to_string(),
            discord_guild_id: None,
            discord_user_id: "999".to_string(),
            submitter_platform: SubmitterPlatform::TwitchChat,
            submitter_name: "DJViewer".to_string(),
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
            target_playlist_id: "pl_1".to_string(),
            target_playlist_name: "Stream Mix".to_string(),
            matched_rule_id: None,
            matched_prefix: None,
            status: SubmissionStatus::PendingApproval,
            spotify_add_state: SpotifyAddState::NotAttempted,
            source: SubmissionSource::Live,
            last_error: None,
            submitted_at: "2026-12-20T00:00:00Z".to_string(),
            resolved_at: None,
        },
    )
    .await
    .unwrap()
    .unwrap();

    let aid = approval_repo::enqueue_pending(
        &pool,
        &approval_repo::NewApprovalEntry {
            history_id: hid,
            target_playlist_id: "pl_1".to_string(),
            duplicate_reason: DuplicateReason::ExactTrackId,
            matched_history_id: None,
            matched_track_id: "4iV5W9uYEdYUVa79Axb7Rh".to_string(),
            matched_isrc: Some("USRC17607839".to_string()),
            matched_title: "Dreams".to_string(),
            matched_artist: "Fleetwood Mac".to_string(),
            similarity_score: Some(1.0),
        },
    )
    .await
    .unwrap();

    let pending = approval_repo::list_pending(&pool).await.unwrap();
    assert_eq!(pending[0].submitter_platform, SubmitterPlatform::TwitchChat);
    assert_eq!(pending[0].submitter_name, "DJViewer");

    approval_repo::resolve_approval_atomic_named(
        &pool,
        aid,
        true,
        ResolvedByType::DiscordButton,
        Some("111222333"),
        Some("AdminSam"),
        None,
    )
    .await
    .unwrap();

    let hist = history_repo::get_by_id(&pool, hid).await.unwrap().unwrap();
    assert_eq!(hist.submitter_name, "DJViewer");
    assert_eq!(hist.approved_by_name.as_deref(), Some("AdminSam"));
}

#[test]
fn twitch_device_login_parsing_url_guard_and_public_creds() {
    assert_eq!(
        parse_device_poll_error(r#"{"status":400,"message":"authorization_pending"}"#),
        TwitchDevicePollResult::Pending
    );
    assert_eq!(
        parse_device_poll_error(r#"{"error":"authorization_pending"}"#),
        TwitchDevicePollResult::Pending
    );
    assert_eq!(
        parse_device_poll_error(r#"{"error":"slow_down"}"#),
        TwitchDevicePollResult::SlowDown
    );
    assert_eq!(
        parse_device_poll_error(r#"{"message":"expired_token"}"#),
        TwitchDevicePollResult::Expired
    );
    assert_eq!(
        parse_device_poll_error(r#"{"error":"access_denied"}"#),
        TwitchDevicePollResult::Denied
    );

    assert!(is_safe_twitch_url("https://www.twitch.tv/activate"));
    assert!(is_safe_twitch_url("https://id.twitch.tv/oauth2/authorize"));
    assert!(!is_safe_twitch_url("http://www.twitch.tv/activate"));
    assert!(!is_safe_twitch_url("https://evil.example/twitch.tv"));

    // Public Device Code Flow credentials do NOT require a client_secret.
    let creds = TwitchCredentials {
        client_id: "public_cid".to_string(),
        client_secret: SecretString::new(""),
        refresh_token: SecretString::new("rt_abc"),
        broadcaster_id: "12345".to_string(),
        channel_login: "streamer".to_string(),
    };
    assert!(creds.is_complete());
}

#[test]
fn twitch_pkce_loopback_callback_and_default_client_id() {
    // RFC 7636 Appendix B test vector for S256 challenge.
    assert_eq!(
        pkce_challenge_s256("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );

    assert_eq!(resolve_client_id(""), DEFAULT_TWITCH_CLIENT_ID);
    assert_eq!(resolve_client_id("  custom123  "), "custom123");

    let url = build_authorize_url(
        TWITCH_AUTHORIZE_URL,
        DEFAULT_TWITCH_CLIENT_ID,
        TWITCH_REDIRECT_URI,
        "chat:read chat:edit",
        "challenge123",
        "state_xyz",
    )
    .unwrap();
    assert!(url.contains("response_type=code"));
    assert!(url.contains("code_challenge=challenge123"));
    assert!(url.contains("code_challenge_method=S256"));
    assert!(url.contains("state=state_xyz"));
    assert!(is_safe_twitch_url(&url));

    // Unrelated browser request (e.g. favicon) is ignored so the listener keeps waiting.
    assert_eq!(
        parse_oauth_callback_request("GET /favicon.ico HTTP/1.1\r\n", TWITCH_CALLBACK_PATH, "state_xyz"),
        Ok(None)
    );
    // Valid callback extracts authorization code.
    assert_eq!(
        parse_oauth_callback_request(
            "GET /twitch/callback?code=auth_abc&state=state_xyz HTTP/1.1\r\n",
            TWITCH_CALLBACK_PATH,
            "state_xyz"
        ),
        Ok(Some("auth_abc".to_string()))
    );
    // CSRF state mismatch rejected.
    assert!(parse_oauth_callback_request(
        "GET /twitch/callback?code=auth_abc&state=wrong HTTP/1.1\r\n",
        TWITCH_CALLBACK_PATH,
        "state_xyz"
    )
    .is_err());
    // User denial rejected cleanly.
    assert!(parse_oauth_callback_request(
        "GET /twitch/callback?error=access_denied&error_description=user+cancelled HTTP/1.1\r\n",
        TWITCH_CALLBACK_PATH,
        "state_xyz"
    )
    .is_err());
}

#[tokio::test]
async fn twitch_custom_rewards_parser_and_multi_playlist_fallback() {
    let raw = r#"{
        "data": [
            {
                "id": "rew_1",
                "title": "Add Song",
                "cost": 500,
                "is_user_input_required": true,
                "is_enabled": true
            },
            {
                "id": "rew_2",
                "title": "Hydrate",
                "cost": 100,
                "is_user_input_required": false,
                "is_enabled": true
            }
        ]
    }"#;
    let rewards = parse_custom_rewards_json(raw).expect("parse custom rewards");
    assert_eq!(rewards.len(), 2);
    assert_eq!(rewards[0].title, "Add Song");
    assert!(rewards[0].is_user_input_required);
    assert!(!rewards[1].is_user_input_required);

    // Legacy single playlist migrates seamlessly into Vec<PlaylistTarget>.
    let pool = open_in_memory().await.unwrap();
    let prot = PlaintextProtector;
    settings_repo::set_plain(&pool, setting_keys::TWITCH_REWARDS_PLAYLIST_ID, "pl_legacy")
        .await
        .unwrap();
    settings_repo::set_plain(&pool, setting_keys::TWITCH_REWARDS_PLAYLIST_NAME, "Legacy Mix")
        .await
        .unwrap();

    let loaded = settings_repo::load_full_settings_draft(&pool, &prot)
        .await
        .unwrap();
    assert_eq!(
        loaded.twitch_rewards_playlists,
        vec![PlaylistTarget {
            playlist_id: "pl_legacy".to_string(),
            playlist_name: "Legacy Mix".to_string(),
        }]
    );

    // Saving multiple playlists persists all of them.
    let mut updated = loaded;
    updated.twitch_rewards_playlists.push(PlaylistTarget {
        playlist_id: "pl_second".to_string(),
        playlist_name: "Second Mix".to_string(),
    });
    settings_repo::save_full_settings_draft(&pool, &updated, &prot)
        .await
        .unwrap();

    let reloaded = settings_repo::load_full_settings_draft(&pool, &prot)
        .await
        .unwrap();
    assert_eq!(reloaded.twitch_rewards_playlists.len(), 2);
    assert_eq!(reloaded.twitch_rewards_playlist_id, "pl_legacy");
}

#[test]
fn discord_extended_approver_authorization_checks_admin_roles_and_names() {
    use spotty_playlist::discord::actions::is_authorized_approver_extended;
    use spotty_playlist::twitch::build_authorize_url_with_options;

    let ids = vec!["111".to_string()];
    let names = vec!["MusicMod".to_string()];
    let roles = vec!["999".to_string()];

    // Explicit user ID
    assert!(is_authorized_approver_extended(
        "111", "other", None, &[], false, &ids, &names, &roles, false
    ));
    // Server admin toggle
    assert!(is_authorized_approver_extended(
        "222", "other", None, &[], true, &ids, &names, &roles, true
    ));
    assert!(!is_authorized_approver_extended(
        "222", "other", None, &[], true, &ids, &names, &roles, false
    ));
    // Role-based
    assert!(is_authorized_approver_extended(
        "333",
        "other",
        None,
        &["999".to_string()],
        false,
        &ids,
        &names,
        &roles,
        false
    ));
    // Case-insensitive username or global display name
    assert!(is_authorized_approver_extended(
        "444", "musicmod", None, &[], false, &ids, &names, &roles, false
    ));
    assert!(is_authorized_approver_extended(
        "444",
        "someone",
        Some("MUSICMOD"),
        &[],
        false,
        &ids,
        &names,
        &roles,
        false
    ));
    // Unauthorized user rejected
    assert!(!is_authorized_approver_extended(
        "555",
        "viewer",
        Some("Random"),
        &["888".to_string()],
        false,
        &ids,
        &names,
        &roles,
        true
    ));

    // force_verify=true parameter appended for dual-account switching
    let url = build_authorize_url_with_options(
        TWITCH_AUTHORIZE_URL,
        DEFAULT_TWITCH_CLIENT_ID,
        TWITCH_REDIRECT_URI,
        "chat:read chat:edit",
        "chal",
        "st",
        true,
    )
    .unwrap();
    assert!(url.contains("force_verify=true"));
}

#[test]
fn twitch_multi_reward_and_multi_command_rules_deduplicate_targets() {
    use spotty_playlist::twitch::{match_command_rules, matched_reward_playlists, TwitchChatMessage, TwitchRedemptionEvent};
    use spotty_playlist::types::{TwitchCommandRule, TwitchRewardRule};

    let event = TwitchRedemptionEvent {
        redemption_id: "r1".to_string(),
        reward_id: "rew_rock".to_string(),
        reward_title: "Add Rock".to_string(),
        user_id: "u1".to_string(),
        user_login: "fan".to_string(),
        user_name: "Fan".to_string(),
        user_input: "https://open.spotify.com/track/4iV5W9uYEdYUVa79Axb7Rh".to_string(),
        redeemed_at: "2026-12-20T00:00:00Z".to_string(),
    };
    let reward_rules = vec![
        TwitchRewardRule {
            enabled: true,
            reward_filter: "rew_rock".to_string(),
            reward_title: "Add Rock".to_string(),
            playlists: vec![
                PlaylistTarget { playlist_id: "pl_rock".to_string(), playlist_name: "Rock".to_string() },
                PlaylistTarget { playlist_id: "pl_mix".to_string(), playlist_name: "Mix".to_string() },
            ],
        },
        TwitchRewardRule {
            enabled: true,
            reward_filter: "add rock".to_string(),
            reward_title: "Add Rock".to_string(),
            playlists: vec![
                PlaylistTarget { playlist_id: "pl_mix".to_string(), playlist_name: "Mix".to_string() },
                PlaylistTarget { playlist_id: "pl_vip".to_string(), playlist_name: "VIP".to_string() },
            ],
        },
        TwitchRewardRule {
            enabled: false,
            reward_filter: "rew_rock".to_string(),
            reward_title: "Disabled".to_string(),
            playlists: vec![PlaylistTarget { playlist_id: "pl_off".to_string(), playlist_name: "Off".to_string() }],
        },
    ];
    let matched = matched_reward_playlists(&event, &reward_rules);
    let ids: Vec<&str> = matched.iter().map(|p| p.playlist_id.as_str()).collect();
    assert_eq!(ids, vec!["pl_rock", "pl_mix", "pl_vip"]);

    let msg = TwitchChatMessage {
        id: "m1".to_string(),
        user_id: "u1".to_string(),
        login: "fan".to_string(),
        display_name: "Fan".to_string(),
        text: "!chill https://open.spotify.com/track/4iV5W9uYEdYUVa79Axb7Rh".to_string(),
        is_broadcaster: false,
        is_mod: false,
        is_vip: false,
        is_sub: true,
    };
    let cmd_rules = vec![
        TwitchCommandRule {
            enabled: true,
            command: "!rock".to_string(),
            role_policy: TwitchRolePolicy::Everyone,
            playlists: vec![PlaylistTarget { playlist_id: "pl_rock".to_string(), playlist_name: "Rock".to_string() }],
        },
        TwitchCommandRule {
            enabled: true,
            command: "!chill".to_string(),
            role_policy: TwitchRolePolicy::Subscribers,
            playlists: vec![
                PlaylistTarget { playlist_id: "pl_chill".to_string(), playlist_name: "Chill".to_string() },
                PlaylistTarget { playlist_id: "pl_mix".to_string(), playlist_name: "Mix".to_string() },
            ],
        },
    ];
    let (args, targets) = match_command_rules(&msg, &cmd_rules).expect("should match !chill");
    assert_eq!(args, "https://open.spotify.com/track/4iV5W9uYEdYUVa79Axb7Rh");
    assert_eq!(targets.len(), 2);
}

#[test]
fn silent_updater_script_handles_elevation_logging_and_portable_swap() {
    use std::path::Path;
    use spotty_playlist::updater::{
        build_silent_update_script, install_path_requires_elevation, is_setup_installer_url,
        ps_single_quote,
    };

    assert!(is_setup_installer_url(
        "https://github.com/DEADALWAYS-4545/SpottyPlaylist/releases/download/v0.1.2-beta.1/SpottyPlaylist-Setup-0.1.2-beta.1.exe"
    ));
    assert!(!is_setup_installer_url(
        "https://github.com/DEADALWAYS-4545/SpottyPlaylist/releases/download/v0.1.2-beta.1/SpottyPlaylist.exe"
    ));
    assert!(install_path_requires_elevation(Path::new(
        "C:\\Program Files\\SpottyPlaylist\\SpottyPlaylist.exe"
    )));
    assert!(!install_path_requires_elevation(Path::new(
        "E:\\Tools\\SpottyPlaylist\\SpottyPlaylist.exe"
    )));
    assert_eq!(ps_single_quote("C:\\O'Brien\\App"), "'C:\\O''Brien\\App'");

    let admin_setup_script = build_silent_update_script(
        Path::new("C:\\Temp\\SpottyPlaylist-Update-0.1.2.exe"),
        Path::new("C:\\Program Files\\SpottyPlaylist\\SpottyPlaylist.exe"),
        4242,
        true,
        Path::new("C:\\Users\\Test\\AppData\\Local\\CommunityPlaylistManager"),
    );
    assert!(admin_setup_script.contains("$useRunAs = $true -and (-not $isAdmin)"));
    assert!(admin_setup_script.contains("if ($true -and (-not $updateFailed))"));
    assert!(admin_setup_script.contains("'/VERYSILENT'"));
    assert!(admin_setup_script.contains("'/SPOTTYUPDATE=1'"));
    assert!(admin_setup_script.contains("'/CLOSEAPPLICATIONS'"));
    assert!(admin_setup_script.contains("Start-Process -FilePath $asset -ArgumentList $setupArgs -Verb RunAs -PassThru"));
    assert!(!admin_setup_script.contains("-Wait -PassThru"));
    assert!(admin_setup_script.contains("WaitForExit(120000)"));
    assert!(admin_setup_script.contains("Show-UpdatePopup"));
    assert!(admin_setup_script.contains("inno_update.log"));
    assert!(admin_setup_script.contains("update.log"));
    assert!(admin_setup_script.contains("Start-Process -FilePath $relaunchExe"));

    let portable_script = build_silent_update_script(
        Path::new("C:\\Temp\\SpottyPlaylist-Update-0.1.2.exe"),
        Path::new("E:\\My Apps\\SpottyPlaylist.exe"),
        9999,
        false,
        Path::new("C:\\Temp\\logs"),
    );
    assert!(portable_script.contains("if ($false -and (-not $updateFailed))"));
    assert!(portable_script.contains(".old"));
    assert!(portable_script.contains("Move-Item"));
    assert!(portable_script.contains("Show-UpdatePopup"));
}
