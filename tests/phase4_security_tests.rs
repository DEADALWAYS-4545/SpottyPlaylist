use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use spotty_playlist::config::{
    is_dpapi_encoded, DpapiProtector, SecretProtector, DPAPI_PREFIX,
};
use spotty_playlist::db::{open_in_memory, settings_repo};
use spotty_playlist::pipeline::{
    build_shortlink_client, extract_short_links, resolve_short_link_with_allowlist, ShortLinkError,
    MAX_REDIRECT_HOPS,
};
use spotty_playlist::types::setting_keys;

async fn start_redirect_mock<F>(handler: F) -> (String, Arc<Mutex<usize>>)
where
    F: Fn(&str) -> (u16, &'static str, Option<String>) + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(Mutex::new(0_usize));
    let hits_bg = hits.clone();
    let handler = Arc::new(handler);

    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0_u8; 2048];
            let n = match stream.read(&mut buf).await {
                Ok(0) | Err(_) => continue,
                Ok(n) => n,
            };
            let req = String::from_utf8_lossy(&buf[..n]);
            let target = req
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("/");
            *hits_bg.lock().unwrap() += 1;

            let (status, reason, location) = handler(target);
            let loc_hdr = match location {
                Some(loc) => format!("Location: {loc}\r\n"),
                None => String::new(),
            };
            let resp = format!(
                "HTTP/1.1 {status} {reason}\r\n{loc_hdr}Content-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    });

    (format!("http://{addr}"), hits)
}

#[tokio::test]
async fn dpapi_roundtrip_legacy_fallback_corrupt_error_and_sqlite_migration() {
    let protector = DpapiProtector::new(true);

    // Empty strings pass through cleanly.
    assert_eq!(protector.protect("").unwrap(), "");

    // Legacy plaintext stored prior to DPAPI upgrade decodes transparently.
    assert_eq!(
        protector.unprotect("legacy_plain_token").unwrap(),
        "legacy_plain_token"
    );

    // Corrupt DPAPI payload fails cleanly without panicking.
    assert!(protector.unprotect(&format!("{DPAPI_PREFIX}!!!not-base64!!!")).is_err());

    #[cfg(target_os = "windows")]
    {
        let secret = "super_secret_spotify_refresh_token_123";
        let encrypted = protector.protect(secret).expect("DPAPI encrypt");
        assert!(is_dpapi_encoded(&encrypted));
        assert!(!encrypted.contains(secret));
        assert_eq!(protector.unprotect(&encrypted).expect("DPAPI decrypt"), secret);

        // SQLite migration test: plaintext -> DPAPI -> plaintext.
        let pool = open_in_memory().await.unwrap();
        let plain = DpapiProtector::new(false);
        settings_repo::set_secret(&pool, setting_keys::DISCORD_BOT_TOKEN, "bot_tok_xyz", &plain)
            .await
            .unwrap();
        let raw_before = settings_repo::get_raw(&pool, setting_keys::DISCORD_BOT_TOKEN, &plain)
            .await
            .unwrap()
            .unwrap();
        assert!(!is_dpapi_encoded(&raw_before));

        // Upgrade to DPAPI.
        let migrated_up = settings_repo::migrate_secret_protection(&pool, &protector)
            .await
            .unwrap();
        assert_eq!(migrated_up, 1);
        let stored_row: (String,) = sqlx::query_as("SELECT value FROM settings WHERE key = ?1")
            .bind(setting_keys::DISCORD_BOT_TOKEN)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert!(is_dpapi_encoded(&stored_row.0));
        assert_eq!(
            settings_repo::get_raw(&pool, setting_keys::DISCORD_BOT_TOKEN, &protector)
                .await
                .unwrap()
                .as_deref(),
            Some("bot_tok_xyz")
        );

        // Migrate back to plaintext for cross-machine DB export.
        protector.set_dpapi_enabled(false);
        let migrated_down = settings_repo::migrate_secret_protection(&pool, &protector)
            .await
            .unwrap();
        assert_eq!(migrated_down, 1);
        let stored_plain: (String,) = sqlx::query_as("SELECT value FROM settings WHERE key = ?1")
            .bind(setting_keys::DISCORD_BOT_TOKEN)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(stored_plain.0, "bot_tok_xyz");
    }
}

#[test]
fn shortlink_extraction_dedups_and_strips_punctuation() {
    let text = "check https://spotify.link/AbC123_x, and https://spotify.link/abc123_x. \
                Ignore https://notspotify.link/evil";
    let links = extract_short_links(text);
    assert_eq!(links, vec!["https://spotify.link/AbC123_x".to_string()]);
}

#[tokio::test]
async fn shortlink_resolver_enforces_host_allowlist_and_hop_limit() {
    let client = build_shortlink_client(Duration::from_secs(2)).unwrap();

    // 1. Disallowed initial host is rejected before any HTTP call.
    let err = resolve_short_link_with_allowlist(
        &client,
        "https://evil.example.com/track",
        &["spotify.link"],
        MAX_REDIRECT_HOPS,
        false,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ShortLinkError::DisallowedHost(_)));

    // 2. Userinfo spoofing is rejected.
    let err = resolve_short_link_with_allowlist(
        &client,
        "https://user:pass@spotify.link/abc",
        &["spotify.link"],
        MAX_REDIRECT_HOPS,
        false,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ShortLinkError::DisallowedHost(_)));

    // 3. Valid redirect directly to open.spotify.com/track/{id} strips query params.
    let (base, hits) = start_redirect_mock(|path| match path {
        "/good" => (
            302,
            "Found",
            Some(
                "https://open.spotify.com/intl-en/track/4iV5W9uYEdYUVa79Axb7Rh?si=share"
                    .to_string(),
            ),
        ),
        "/evil" => (302, "Found", Some("https://evil.example.com/phish".to_string())),
        "/scheme" => (302, "Found", Some("javascript:alert(1)".to_string())),
        "/loop1" => (302, "Found", Some("/loop2".to_string())),
        "/loop2" => (302, "Found", Some("/loop3".to_string())),
        "/loop3" => (302, "Found", Some("/loop4".to_string())),
        "/loop4" => (302, "Found", Some("/loop1".to_string())),
        _ => (404, "Not Found", None),
    })
    .await;

    let resolved = resolve_short_link_with_allowlist(
        &client,
        &format!("{base}/good"),
        &["127.0.0.1"],
        MAX_REDIRECT_HOPS,
        false,
    )
    .await
    .expect("valid track redirect");
    assert_eq!(resolved, "https://open.spotify.com/track/4iV5W9uYEdYUVa79Axb7Rh");

    // 4. Redirect to arbitrary external host is blocked immediately.
    let err = resolve_short_link_with_allowlist(
        &client,
        &format!("{base}/evil"),
        &["127.0.0.1"],
        MAX_REDIRECT_HOPS,
        false,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ShortLinkError::DisallowedHost(ref h) if h == "evil.example.com"));

    // 5. Redirect to non-HTTP(S) scheme is blocked immediately.
    let err = resolve_short_link_with_allowlist(
        &client,
        &format!("{base}/scheme"),
        &["127.0.0.1"],
        MAX_REDIRECT_HOPS,
        false,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ShortLinkError::DisallowedScheme(_)));

    // 6. Redirect loop exceeding MAX_REDIRECT_HOPS is rejected.
    let hits_before = *hits.lock().unwrap();
    let err = resolve_short_link_with_allowlist(
        &client,
        &format!("{base}/loop1"),
        &["127.0.0.1"],
        MAX_REDIRECT_HOPS,
        false,
    )
    .await
    .unwrap_err();
    assert_eq!(err, ShortLinkError::TooManyRedirects);
    let hits_after = *hits.lock().unwrap();
    assert_eq!(hits_after - hits_before, MAX_REDIRECT_HOPS);
}

#[tokio::test]
async fn background_worker_exits_promptly_on_cancel_and_shutdown_command() {
    use spotty_playlist::types::UiCommand;
    use spotty_playlist::worker::BackgroundWorker;
    use tokio_util::sync::CancellationToken;

    // 1. CancellationToken exits cleanly without hanging.
    let pool = open_in_memory().await.unwrap();
    let cancel = CancellationToken::new();
    let protector = Arc::new(DpapiProtector::new(false));
    let (worker, _channels) = BackgroundWorker::new(pool.clone(), protector.clone(), cancel.clone());
    let handle = tokio::spawn(worker.run());
    cancel.cancel();
    tokio::time::timeout(Duration::from_secs(2), handle)
        .await
        .expect("worker must exit promptly on cancel")
        .unwrap();

    // 2. UiCommand::Shutdown cancels the token and exits cleanly.
    let cancel2 = CancellationToken::new();
    let (worker2, channels2) = BackgroundWorker::new(pool, protector, cancel2.clone());
    let handle2 = tokio::spawn(worker2.run());
    channels2.cmd_tx.send(UiCommand::Shutdown).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), handle2)
        .await
        .expect("worker must exit promptly on Shutdown")
        .unwrap();
    assert!(cancel2.is_cancelled());
}

#[cfg(target_os = "windows")]
#[test]
fn single_instance_mutex_blocks_second_acquire_and_releases_on_drop() {
    use spotty_playlist::instance::SingleInstanceGuard;

    let name = format!(
        r"Local\SpottyPlaylist_Test_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );

    let first = SingleInstanceGuard::acquire_named(&name)
        .expect("first mutex acquire must succeed")
        .expect("first instance must own the mutex");

    let second = SingleInstanceGuard::acquire_named(&name)
        .expect("second mutex acquire must not error");
    assert!(second.is_none(), "second instance must be rejected while first holds mutex");

    drop(first);

    let third = SingleInstanceGuard::acquire_named(&name)
        .expect("third mutex acquire must succeed")
        .expect("mutex must be released after drop");
    drop(third);
}
