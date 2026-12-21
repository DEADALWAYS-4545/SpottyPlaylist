use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use spotty_playlist::spotify::{RefreshTokenStore, SpotifyClient, SpotifyEndpoints};
use spotty_playlist::types::{SecretString, SpotifyCredentials};

#[derive(Clone, Debug)]
struct RecordedRequest {
    method: String,
    target: String,
    body: String,
}

#[derive(Default)]
struct MemoryRefreshStore(Mutex<Vec<String>>);

#[async_trait]
impl RefreshTokenStore for MemoryRefreshStore {
    async fn persist_refresh_token(&self, new_refresh_token: &str) -> Result<(), String> {
        self.0.lock().unwrap().push(new_refresh_token.to_string());
        Ok(())
    }
}

async fn start_mock_server<F>(handler: F) -> (String, Arc<Mutex<Vec<RecordedRequest>>>)
where
    F: Fn(&RecordedRequest, usize) -> (u16, &'static str, Vec<(&'static str, &'static str)>, String)
        + Send
        + Sync
        + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock port");
    let addr = listener.local_addr().unwrap();
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded_bg = recorded.clone();
    let handler = Arc::new(handler);

    tokio::spawn(async move {
        let mut req_idx = 0_usize;
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = Vec::new();
            let mut chunk = [0_u8; 4096];
            let header_end = loop {
                let n = match stream.read(&mut chunk).await {
                    Ok(0) | Err(_) => break None,
                    Ok(n) => n,
                };
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break Some(pos + 4);
                }
            };
            let Some(header_end) = header_end else {
                continue;
            };

            let header_str = String::from_utf8_lossy(&buf[..header_end]).to_string();
            let mut lines = header_str.lines();
            let start_line = lines.next().unwrap_or("");
            let mut parts = start_line.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let target = parts.next().unwrap_or("").to_string();

            let content_length = lines
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    if k.eq_ignore_ascii_case("content-length") {
                        v.trim().parse::<usize>().ok()
                    } else {
                        None
                    }
                })
                .unwrap_or(0);

            while buf.len() < header_end + content_length {
                let n = match stream.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                buf.extend_from_slice(&chunk[..n]);
            }

            let body = String::from_utf8_lossy(
                &buf[header_end..buf.len().min(header_end + content_length)],
            )
            .to_string();

            let req = RecordedRequest {
                method,
                target,
                body,
            };
            let idx = req_idx;
            req_idx += 1;
            recorded_bg.lock().unwrap().push(req.clone());

            let (status, reason, extra_headers, resp_body) = handler(&req, idx);
            let mut resp = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                resp_body.len()
            );
            for (k, v) in extra_headers {
                resp.push_str(&format!("{k}: {v}\r\n"));
            }
            resp.push_str("\r\n");
            resp.push_str(&resp_body);
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    });

    (format!("http://{addr}"), recorded)
}

#[tokio::test]
async fn token_refresh_rotation_and_items_batching_and_resilient_deserialization() {
    let store = Arc::new(MemoryRefreshStore::default());
    let (base, recorded) = start_mock_server(|req, _idx| match (req.method.as_str(), req.target.as_str()) {
        ("POST", "/api/token") => (
            200,
            "OK",
            vec![],
            r#"{"access_token":"tok_1","token_type":"Bearer","expires_in":3600,"refresh_token":"rt_new"}"#.to_string(),
        ),
        ("POST", "/v1/playlists/pl_test/items") => (
            201,
            "Created",
            vec![],
            r#"{"snapshot_id":"snap_batch"}"#.to_string(),
        ),
        ("GET", t) if t.starts_with("/v1/playlists/pl_test/items") => (
            200,
            "OK",
            vec![],
            r#"{
                "items": [
                    {
                        "added_at": "2026-03-01T00:00:00Z",
                        "item": {
                            "id": "track_new_shape",
                            "uri": "spotify:track:track_new_shape",
                            "type": "track",
                            "name": "New Shape Song",
                            "artists": [{"name": "Artist A"}],
                            "album": {"name": "Album A"},
                            "duration_ms": 180000,
                            "external_ids": {"isrc": "usrc10000001"}
                        }
                    },
                    {
                        "added_at": "2026-01-01T00:00:00Z",
                        "track": {
                            "id": "track_legacy_shape",
                            "uri": "spotify:track:track_legacy_shape",
                            "type": "track",
                            "name": "Legacy Shape Song",
                            "artists": [{"name": "Artist B"}],
                            "album": {"name": "Album B"},
                            "duration_ms": 200000
                        }
                    },
                    {
                        "added_at": "2026-02-01T00:00:00Z",
                        "item": {
                            "id": "ep_skip_me",
                            "type": "episode",
                            "name": "Podcast Episode"
                        }
                    }
                ],
                "next": null,
                "total": 3,
                "limit": 100,
                "offset": 0
            }"#
            .to_string(),
        ),
        ("GET", "/v1/tracks/track_no_isrc") => (
            200,
            "OK",
            vec![],
            r#"{
                "id": "track_no_isrc",
                "uri": "spotify:track:track_no_isrc",
                "type": "track",
                "name": "No ISRC Track",
                "artists": [{"name": "Indie Artist"}],
                "album": {"name": "Demo EP"},
                "duration_ms": 150000
            }"#
            .to_string(),
        ),
        _ => (404, "Not Found", vec![], r#"{"error":{"status":404,"message":"not found"}}"#.to_string()),
    })
    .await;

    let client = SpotifyClient::new(
        SpotifyCredentials {
            client_id: "cid".to_string(),
            client_secret: SecretString::new("csecret"),
            refresh_token: SecretString::new("rt_old"),
            market: None,
        },
        SpotifyEndpoints {
            accounts_base: base.clone(),
            api_base: base,
        },
        Some(store.clone()),
    )
    .unwrap();

    // 1. Add 105 URIs — must split into 2 POST /v1/playlists/pl_test/items calls (100 + 5).
    let uris: Vec<String> = (0..105).map(|i| format!("spotify:track:id_{i:04}")).collect();
    let snaps = client.add_playlist_items("pl_test", &uris).await.unwrap();
    assert_eq!(snaps.len(), 2);

    // Verify rotated refresh_token was persisted once.
    assert_eq!(store.0.lock().unwrap().as_slice(), &["rt_new".to_string()]);

    // 2. Read playlist items — must handle both `item` and `track` fields and skip episodes.
    let items = client.list_playlist_items("pl_test").await.unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].track.isrc.as_deref(), Some("USRC10000001"));
    assert_eq!(items[1].track.isrc, None);

    // 3. Single track without external_ids deserializes cleanly with isrc = None.
    let single = client.get_track("track_no_isrc").await.unwrap();
    assert_eq!(single.title, "No ISRC Track");
    assert_eq!(single.isrc, None);

    // Confirm 2 batch POSTs hit the 2026 `/items` endpoint with 100 and 5 URIs respectively.
    let post_items_bodies: Vec<serde_json::Value> = recorded
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.method == "POST" && r.target == "/v1/playlists/pl_test/items")
        .map(|r| serde_json::from_str(&r.body).expect("valid JSON POST /items body"))
        .collect();
    assert_eq!(post_items_bodies.len(), 2);
    assert_eq!(post_items_bodies[0]["uris"].as_array().unwrap().len(), 100);
    assert_eq!(post_items_bodies[1]["uris"].as_array().unwrap().len(), 5);
}

#[tokio::test]
async fn retries_once_on_401_and_honors_429_retry_after() {
    let calls = Arc::new(Mutex::new(0_usize));
    let calls_ref = calls.clone();
    let (base, recorded) = start_mock_server(move |req, _idx| {
        if req.method == "POST" && req.target == "/api/token" {
            return (
                200,
                "OK",
                vec![],
                r#"{"access_token":"tok_refreshed","token_type":"Bearer","expires_in":3600}"#
                    .to_string(),
            );
        }
        if req.method == "GET" && req.target == "/v1/me/playlists?limit=1&offset=0" {
            let mut c = calls_ref.lock().unwrap();
            *c += 1;
            return match *c {
                1 => (401, "Unauthorized", vec![], r#"{"error":{"status":401,"message":"expired"}}"#.to_string()),
                2 => (
                    429,
                    "Too Many Requests",
                    vec![("Retry-After", "0")],
                    r#"{"error":{"status":429,"message":"slow down"}}"#.to_string(),
                ),
                _ => (
                    200,
                    "OK",
                    vec![],
                    r#"{"items":[],"next":null,"total":7,"limit":1,"offset":0}"#.to_string(),
                ),
            };
        }
        (404, "Not Found", vec![], "{}".to_string())
    })
    .await;

    let client = SpotifyClient::new(
        SpotifyCredentials {
            client_id: "cid".to_string(),
            client_secret: SecretString::new("csecret"),
            refresh_token: SecretString::new("rt_ok"),
            market: None,
        },
        SpotifyEndpoints {
            accounts_base: base.clone(),
            api_base: base,
        },
        None,
    )
    .unwrap();

    let total = client.test_connection().await.unwrap();
    assert_eq!(total, 7);

    let token_hits = recorded
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.method == "POST" && r.target == "/api/token")
        .count();
    // Initial fetch + 1 forced refresh on 401.
    assert_eq!(token_hits, 2);
}
