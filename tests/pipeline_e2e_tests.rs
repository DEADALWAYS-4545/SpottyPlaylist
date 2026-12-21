use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use tokio::sync::{mpsc, watch};

use spotty_playlist::db::{
    approval_repo, history_repo, open_in_memory, routing_repo, settings_repo,
};
use spotty_playlist::error::SpotifyError;
use spotty_playlist::pipeline::{
    ApprovalOutcome, DiscordMessenger, PipelineProcessor, SpotifyService, SubmissionInput,
};
use spotty_playlist::spotify::{PlaylistSummary, SpotifyPlaylistItem};
use spotty_playlist::types::{
    setting_keys, NewRoutingRule, ResolvedByType, RoutingMode, StatusSnapshot, SubmissionSource,
    SubmissionStatus, SubmitterPlatform, TrackMetadata,
};

#[derive(Default)]
struct MockSpotify {
    add_batches: Mutex<Vec<(String, Vec<String>)>>,
}

#[async_trait]
impl SpotifyService for MockSpotify {
    async fn get_track(&self, track_id: &str) -> Result<TrackMetadata, SpotifyError> {
        Ok(TrackMetadata {
            track_id: track_id.to_string(),
            track_uri: format!("spotify:track:{track_id}"),
            isrc: Some(format!("ISRC-{track_id}")),
            title: format!("Title {track_id}"),
            primary_artist: format!("Artist {track_id}"),
            all_artists: vec![format!("Artist {track_id}")],
            album_name: "Test Album".to_string(),
            duration_ms: 190_000,
        })
    }

    async fn add_playlist_items(
        &self,
        playlist_id: &str,
        track_uris: &[String],
    ) -> Result<Vec<Option<String>>, SpotifyError> {
        self.add_batches
            .lock()
            .unwrap()
            .push((playlist_id.to_string(), track_uris.to_vec()));
        Ok(vec![Some("snap_mock".to_string())])
    }

    async fn list_my_playlists(&self) -> Result<Vec<PlaylistSummary>, SpotifyError> {
        Ok(Vec::new())
    }

    async fn create_playlist(
        &self,
        name: &str,
        description: Option<&str>,
        public: bool,
    ) -> Result<PlaylistSummary, SpotifyError> {
        Ok(PlaylistSummary {
            playlist_id: "pl_created".to_string(),
            name: name.to_string(),
            description: description.unwrap_or_default().to_string(),
            is_public: public,
            item_count: 0,
            snapshot_id: None,
        })
    }

    async fn list_playlist_items(
        &self,
        _playlist_id: &str,
    ) -> Result<Vec<SpotifyPlaylistItem>, SpotifyError> {
        Ok(Vec::new())
    }
}

#[derive(Default)]
struct MockMessenger {
    fail_replies: Mutex<bool>,
    replies: Mutex<Vec<String>>,
    prompts: Mutex<Vec<(i64, String)>>,
    edited: Mutex<Vec<(String, String)>>,
    deleted: Mutex<Vec<String>>,
}

#[async_trait]
impl DiscordMessenger for MockMessenger {
    async fn send_reply(
        &self,
        _channel_id: &str,
        reply_to_message_id: &str,
        content: &str,
    ) -> Result<String, String> {
        if *self.fail_replies.lock().unwrap() {
            return Err("mock Discord reply outage".to_string());
        }
        self.replies.lock().unwrap().push(content.to_string());
        Ok(format!("reply-{reply_to_message_id}"))
    }

    async fn send_approval_prompt(
        &self,
        _channel_id: &str,
        reply_to_message_id: &str,
        approval_id: i64,
        content: &str,
    ) -> Result<String, String> {
        self.prompts
            .lock()
            .unwrap()
            .push((approval_id, content.to_string()));
        Ok(format!("prompt-{reply_to_message_id}"))
    }

    async fn edit_approval_prompt_resolved(
        &self,
        _channel_id: &str,
        message_id: &str,
        content: &str,
    ) -> Result<(), String> {
        self.edited
            .lock()
            .unwrap()
            .push((message_id.to_string(), content.to_string()));
        Ok(())
    }

    async fn delete_message(&self, _channel_id: &str, message_id: &str) -> Result<(), String> {
        self.deleted.lock().unwrap().push(message_id.to_string());
        Ok(())
    }
}

fn track_id_22(n: usize) -> String {
    format!("Trk{:019}", n)
}

fn msg_input(msg_id: &str, channel_id: &str, content: &str, source: SubmissionSource) -> SubmissionInput {
    SubmissionInput {
        discord_message_id: msg_id.to_string(),
        discord_channel_id: channel_id.to_string(),
        discord_guild_id: Some("100".to_string()),
        discord_channel_name: "music".to_string(),
        discord_user_id: "999".to_string(),
        submitter_platform: SubmitterPlatform::Discord,
        submitter_name: "Member".to_string(),
        is_bot: false,
        content: content.to_string(),
        submitted_at: "2026-12-19T02:00:00Z".to_string(),
        source,
    }
}

#[tokio::test]
async fn live_auto_delete_guard_broadcast_and_concurrent_approval_race() {
    let pool = open_in_memory().await.unwrap();
    settings_repo::set_bool(&pool, setting_keys::DISCORD_AUTO_DELETE_MESSAGE, true)
        .await
        .unwrap();

    // Broadcast channel -> 2 playlists.
    routing_repo::insert_rule(
        &pool,
        &NewRoutingRule {
            discord_guild_id: Some("100".to_string()),
            discord_channel_id: "200".to_string(),
            discord_channel_name: "music".to_string(),
            rule_mode: RoutingMode::Broadcast,
            prefix: None,
            is_fallback: false,
            target_playlist_id: "pl_one".to_string(),
            target_playlist_name: "Playlist One".to_string(),
            priority: 10,
            enabled: true,
        },
    )
    .await
    .unwrap();
    routing_repo::insert_rule(
        &pool,
        &NewRoutingRule {
            discord_guild_id: Some("100".to_string()),
            discord_channel_id: "200".to_string(),
            discord_channel_name: "music".to_string(),
            rule_mode: RoutingMode::Broadcast,
            prefix: None,
            is_fallback: false,
            target_playlist_id: "pl_two".to_string(),
            target_playlist_name: "Playlist Two".to_string(),
            priority: 20,
            enabled: true,
        },
    )
    .await
    .unwrap();

    let spotify = Arc::new(MockSpotify::default());
    let messenger = Arc::new(MockMessenger::default());
    let (evt_tx, _evt_rx) = mpsc::unbounded_channel();
    let (status_tx, _status_rx) = watch::channel(StatusSnapshot::default());

    let proc = Arc::new(PipelineProcessor::new(
        pool.clone(),
        spotify.clone(),
        messenger.clone(),
        evt_tx,
        status_tx,
    ));

    let tid = track_id_22(1);
    let url = format!("https://open.spotify.com/track/{tid}?si=share123");

    // 1. Clean drop mirrors to both playlists and auto-deletes after reply succeeds.
    let rep = proc
        .process_message(msg_input("1001", "200", &url, SubmissionSource::Live))
        .await
        .unwrap();
    assert_eq!(rep.added_count, 2);
    assert!(rep.deleted_source_message);
    assert_eq!(messenger.deleted.lock().unwrap().as_slice(), &["1001".to_string()]);

    // 2. Re-processing identical message ID (LIVE/CATCHUP overlap) is strictly idempotent.
    let overlap = proc
        .process_message(msg_input("1001", "200", &url, SubmissionSource::Catchup))
        .await
        .unwrap();
    assert_eq!(overlap.skipped_idempotent, 2);
    assert_eq!(overlap.added_count, 0);

    // 3. New message with same track triggers duplicate approval queue for BOTH playlists.
    let dup_rep = proc
        .process_message(msg_input("1002", "200", &url, SubmissionSource::Live))
        .await
        .unwrap();
    assert_eq!(dup_rep.pending_count, 2);

    let pending = approval_repo::list_pending(&pool).await.unwrap();
    assert_eq!(pending.len(), 2);
    let target_approval_id = pending[0].approval_id;

    // 4. Simultaneous Discord button + Local UI resolution must call Spotify EXACTLY ONCE.
    let p1 = proc.clone();
    let p2 = proc.clone();
    let (r1, r2) = tokio::join!(
        p1.resolve_approval(
            target_approval_id,
            true,
            ResolvedByType::DiscordButton,
            Some("424242"),
            None,
        ),
        p2.resolve_approval(
            target_approval_id,
            true,
            ResolvedByType::LocalUi,
            None,
            None,
        )
    );
    let outcomes = [r1.unwrap(), r2.unwrap()];
    let synced_count = outcomes
        .iter()
        .filter(|o| matches!(o, ApprovalOutcome::ApprovedSynced))
        .count();
    let already_count = outcomes
        .iter()
        .filter(|o| matches!(o, ApprovalOutcome::AlreadyResolved))
        .count();
    assert_eq!(synced_count, 1);
    assert_eq!(already_count, 1);
    assert_eq!(messenger.edited.lock().unwrap().len(), 1);

    // 5. Auto-delete MUST NOT delete the member's message when reply fails.
    *messenger.fail_replies.lock().unwrap() = true;
    let tid2 = track_id_22(2);
    let rep_fail_reply = proc
        .process_message(msg_input(
            "1003",
            "200",
            &format!("spotify:track:{tid2}"),
            SubmissionSource::Live,
        ))
        .await
        .unwrap();
    assert!(!rep_fail_reply.deleted_source_message);
    assert!(!messenger.deleted.lock().unwrap().contains(&"1003".to_string()));
}

#[tokio::test]
async fn catchup_batches_up_to_100_uris_and_flags_intra_batch_duplicates() {
    let pool = open_in_memory().await.unwrap();
    routing_repo::insert_rule(
        &pool,
        &NewRoutingRule {
            discord_guild_id: Some("100".to_string()),
            discord_channel_id: "300".to_string(),
            discord_channel_name: "catchup".to_string(),
            rule_mode: RoutingMode::OneToOne,
            prefix: None,
            is_fallback: false,
            target_playlist_id: "pl_bulk".to_string(),
            target_playlist_name: "Bulk Playlist".to_string(),
            priority: 10,
            enabled: true,
        },
    )
    .await
    .unwrap();

    let spotify = Arc::new(MockSpotify::default());
    let messenger = Arc::new(MockMessenger::default());
    let (evt_tx, _evt_rx) = mpsc::unbounded_channel();
    let (status_tx, _status_rx) = watch::channel(StatusSnapshot::default());

    let proc = PipelineProcessor::new(
        pool.clone(),
        spotify.clone(),
        messenger,
        evt_tx,
        status_tx,
    );

    // 105 unique clean tracks + 1 intra-batch duplicate of track #1.
    let mut inputs: Vec<SubmissionInput> = (0..105)
        .map(|i| {
            let tid = track_id_22(i + 100);
            msg_input(
                &(2000 + i).to_string(),
                "300",
                &format!("https://open.spotify.com/track/{tid}"),
                SubmissionSource::Catchup,
            )
        })
        .collect();
    inputs.push(msg_input(
        "2999",
        "300",
        &format!("spotify:track:{}", track_id_22(101)),
        SubmissionSource::Catchup,
    ));

    let (report, completed_ids) = proc.process_catchup_batch(inputs).await.unwrap();
    assert_eq!(completed_ids.len(), 106);
    assert_eq!(report.added_count, 105);
    assert_eq!(report.pending_count, 1);
    assert_eq!(report.spotify_batch_calls, 2);

    {
        let batches = spotify.add_batches.lock().unwrap();
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].1.len(), 100);
        assert_eq!(batches[1].1.len(), 5);
    }

    let hist = history_repo::list_recent(&pool, 200, 0).await.unwrap();
    let pending_rows = hist
        .iter()
        .filter(|h| h.status == SubmissionStatus::PendingApproval)
        .count();
    assert_eq!(pending_rows, 1);
}
