use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use reqwest::{Client, Url};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

/// Public Twitch Client ID registered for SpottyPlaylist (`Client Type: Public`).
/// Safe to embed in distributed binaries — never contains or uses a `client_secret`.
pub const DEFAULT_TWITCH_CLIENT_ID: &str = "ebohyliitox45b6d65nhc1mna2zjpe";

/// Exact OAuth redirect URL registered on the Twitch Developer Console.
pub const TWITCH_REDIRECT_URI: &str = "http://localhost:43821/twitch/callback";
pub const TWITCH_CALLBACK_PORT: u16 = 43821;
pub const TWITCH_CALLBACK_PATH: &str = "/twitch/callback";
pub const TWITCH_AUTHORIZE_URL: &str = "https://id.twitch.tv/oauth2/authorize";

/// Return the active Twitch Client ID: custom override if provided, otherwise the built-in public ID.
pub fn resolve_client_id(custom: &str) -> String {
    let trimmed = custom.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    if let Some(env_id) = option_env!("SPOTTY_TWITCH_CLIENT_ID") {
        let e = env_id.trim();
        if !e.is_empty() {
            return e.to_string();
        }
    }
    DEFAULT_TWITCH_CLIENT_ID.to_string()
}

/// Generated PKCE verifier + SHA-256 challenge pair.
#[derive(Debug, Clone)]
pub struct PkcePair {
    pub verifier: String,
    pub challenge: String,
}

/// Compute RFC 7636 `S256` PKCE challenge (`BASE64URL_NOPAD(SHA256(verifier))`).
pub fn pkce_challenge_s256(verifier: &str) -> String {
    let hash = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(hash)
}

/// Generate a cryptographically random PKCE verifier and its `S256` challenge.
pub fn generate_pkce_pair() -> Result<PkcePair, String> {
    let mut raw = [0_u8; 48];
    fill_os_random(&mut raw)?;
    let verifier = URL_SAFE_NO_PAD.encode(raw); // 64 URL-safe chars (RFC 7636 allows 43..=128)
    let challenge = pkce_challenge_s256(&verifier);
    Ok(PkcePair {
        verifier,
        challenge,
    })
}

/// Generate a cryptographically random CSRF `state` token (48 hex chars).
pub fn generate_oauth_state() -> Result<String, String> {
    let mut raw = [0_u8; 24];
    fill_os_random(&mut raw)?;
    Ok(hex::encode(raw))
}

#[cfg(target_os = "windows")]
fn fill_os_random(buf: &mut [u8]) -> Result<(), String> {
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(
            h_algorithm: *mut core::ffi::c_void,
            pb_buffer: *mut u8,
            cb_buffer: u32,
            dw_flags: u32,
        ) -> i32;
    }
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
    let status = unsafe {
        BCryptGenRandom(
            core::ptr::null_mut(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(format!("BCryptGenRandom failed (NTSTATUS 0x{status:08x})"))
    }
}

#[cfg(not(target_os = "windows"))]
fn fill_os_random(buf: &mut [u8]) -> Result<(), String> {
    use std::io::Read;
    let mut f = std::fs::File::open("/dev/urandom").map_err(|e| e.to_string())?;
    f.read_exact(buf).map_err(|e| e.to_string())
}

/// Build the Twitch OAuth 2.0 Authorization Code + PKCE browser URL.
pub fn build_authorize_url(
    authorize_endpoint: &str,
    client_id: &str,
    redirect_uri: &str,
    scopes: &str,
    code_challenge: &str,
    state: &str,
) -> Result<String, String> {
    build_authorize_url_with_options(
        authorize_endpoint,
        client_id,
        redirect_uri,
        scopes,
        code_challenge,
        state,
        false,
    )
}

/// Build the Twitch OAuth 2.0 Authorization Code + PKCE URL, optionally forcing
/// Twitch's account/consent picker (`force_verify=true`) so users can sign into a second account.
pub fn build_authorize_url_with_options(
    authorize_endpoint: &str,
    client_id: &str,
    redirect_uri: &str,
    scopes: &str,
    code_challenge: &str,
    state: &str,
    force_verify: bool,
) -> Result<String, String> {
    let mut params = vec![
        ("client_id", client_id.trim()),
        ("redirect_uri", redirect_uri.trim()),
        ("response_type", "code"),
        ("scope", scopes.trim()),
        ("code_challenge", code_challenge),
        ("code_challenge_method", "S256"),
        ("state", state),
    ];
    if force_verify {
        params.push(("force_verify", "true"));
    }
    let url = Url::parse_with_params(authorize_endpoint, &params)
        .map_err(|e| format!("Failed to build Twitch authorize URL: {e}"))?;
    Ok(url.to_string())
}

/// Parse the HTTP request line sent by the user's browser to the loopback callback listener.
///
/// Returns:
/// - `Ok(None)` for unrelated browser requests (e.g. `/favicon.ico`) so the listener keeps waiting.
/// - `Ok(Some(code))` when path and CSRF `state` both match and an authorization `code` is present.
/// - `Err(reason)` if Twitch returned an error or the CSRF `state` did not match.
pub fn parse_oauth_callback_request(
    http_request_head: &str,
    expected_path: &str,
    expected_state: &str,
) -> Result<Option<String>, String> {
    let first_line = http_request_head.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    if method != "GET" || target.is_empty() {
        return Ok(None);
    }

    let parsed = Url::parse(&format!("http://localhost{target}"))
        .map_err(|e| format!("Malformed callback URL: {e}"))?;
    if parsed.path() != expected_path {
        return Ok(None);
    }

    let mut code: Option<String> = None;
    let mut state: Option<String> = None;
    let mut error: Option<String> = None;
    let mut error_desc: Option<String> = None;

    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => state = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            "error_description" => error_desc = Some(v.into_owned()),
            _ => {}
        }
    }

    if let Some(err) = error {
        let detail = error_desc.unwrap_or_else(|| err.clone());
        return Err(format!("Twitch sign-in denied: {detail}"));
    }

    let got_state = state.unwrap_or_default();
    if got_state != expected_state {
        return Err("Twitch sign-in failed security check (state mismatch).".to_string());
    }

    let auth_code = code
        .filter(|c| !c.trim().is_empty())
        .ok_or_else(|| "Twitch callback did not include an authorization code.".to_string())?;

    Ok(Some(auth_code))
}

/// Listen strictly on loopback (`127.0.0.1:43821`, plus `[::1]:43821` when available)
/// until Twitch redirects the browser back with a valid authorization `code`.
pub async fn await_loopback_callback(
    port: u16,
    expected_path: &str,
    expected_state: &str,
    cancel: CancellationToken,
    timeout: Duration,
) -> Result<String, String> {
    let v4 = TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| {
            format!("Could not listen on localhost:{port} (is another sign-in open?): {e}")
        })?;
    let v6 = TcpListener::bind(("::1", port)).await.ok();

    let deadline = tokio::time::Instant::now() + timeout;

    loop {
        if tokio::time::Instant::now() >= deadline {
            return Err("Twitch sign-in timed out. Please try again.".to_string());
        }

        let accept_res = match &v6 {
            Some(v6_listener) => {
                tokio::select! {
                    _ = cancel.cancelled() => return Err("Twitch sign-in cancelled.".to_string()),
                    _ = tokio::time::sleep_until(deadline) => return Err("Twitch sign-in timed out. Please try again.".to_string()),
                    res = v4.accept() => res,
                    res = v6_listener.accept() => res,
                }
            }
            None => {
                tokio::select! {
                    _ = cancel.cancelled() => return Err("Twitch sign-in cancelled.".to_string()),
                    _ = tokio::time::sleep_until(deadline) => return Err("Twitch sign-in timed out. Please try again.".to_string()),
                    res = v4.accept() => res,
                }
            }
        };

        let Ok((stream, _peer)) = accept_res else {
            continue;
        };

        match handle_callback_connection(stream, expected_path, expected_state).await {
            Ok(Some(code)) => return Ok(code),
            Ok(None) => continue,
            Err(err) => return Err(err),
        }
    }
}

async fn handle_callback_connection(
    mut stream: TcpStream,
    expected_path: &str,
    expected_state: &str,
) -> Result<Option<String>, String> {
    let mut buf = [0_u8; 4096];
    let n = match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf)).await {
        Ok(Ok(n)) if n > 0 => n,
        _ => return Ok(None),
    };
    let req_head = String::from_utf8_lossy(&buf[..n]);

    match parse_oauth_callback_request(&req_head, expected_path, expected_state) {
        Ok(Some(code)) => {
            send_plain_response(
                &mut stream,
                "200 OK",
                "SpottyPlaylist connected to Twitch!\r\nYou can close this browser tab and return to the app.",
            )
            .await;
            Ok(Some(code))
        }
        Ok(None) => {
            send_plain_response(&mut stream, "404 Not Found", "Not found.").await;
            Ok(None)
        }
        Err(err) => {
            let msg = format!("SpottyPlaylist sign-in failed:\r\n{err}\r\nYou can close this tab.");
            send_plain_response(&mut stream, "400 Bad Request", &msg).await;
            Err(err)
        }
    }
}

/// Pure `text/plain` response (zero HTML served anywhere by SpottyPlaylist).
async fn send_plain_response(stream: &mut TcpStream, status: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes()).await;
    let _ = stream.flush().await;
}

/// Exchange a PKCE authorization `code` for `(access_token, refresh_token, expires_in)` without a `client_secret`.
pub async fn exchange_authorization_code(
    http: &Client,
    token_url: &str,
    client_id: &str,
    code: &str,
    code_verifier: &str,
    redirect_uri: &str,
) -> Result<(String, String, i64), String> {
    let resp = http
        .post(token_url)
        .form(&[
            ("client_id", client_id.trim()),
            ("code", code.trim()),
            ("code_verifier", code_verifier),
            ("grant_type", "authorization_code"),
            ("redirect_uri", redirect_uri.trim()),
        ])
        .send()
        .await
        .map_err(|e| format!("Twitch token exchange failed: {e}"))?;

    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let snippet: String = body.chars().take(160).collect();
        return Err(format!("Twitch token exchange failed (HTTP {status}): {snippet}"));
    }

    let parsed: ExchangeTokenResponse = serde_json::from_str(&body)
        .map_err(|e| format!("Invalid Twitch token response: {e}"))?;
    let refresh = parsed.refresh_token.unwrap_or_default();
    if refresh.trim().is_empty() {
        return Err("Twitch did not return a refresh token.".to_string());
    }
    Ok((
        parsed.access_token,
        refresh,
        parsed.expires_in.unwrap_or(3600).max(60),
    ))
}

#[derive(Deserialize)]
struct ExchangeTokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<i64>,
}
