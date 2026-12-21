use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;
use tokio::sync::Mutex;
use tracing::{info, warn};

use crate::types::{TwitchCredentials, TwitchCustomReward};

const HTTP_TIMEOUT_SECS: u64 = 12;

/// Scopes requested by the one-click Twitch Device Code login.
pub const DEFAULT_TWITCH_SCOPES: &str =
    "channel:read:redemptions channel:manage:redemptions chat:read chat:edit";

/// Endpoint configuration for Twitch OAuth2 and Helix API (overridable for testing).
#[derive(Debug, Clone)]
pub struct TwitchAuthEndpoints {
    pub device_url: String,
    pub token_url: String,
    pub users_url: String,
    pub eventsub_url: String,
    pub redemptions_url: String,
    pub custom_rewards_url: String,
}

impl Default for TwitchAuthEndpoints {
    fn default() -> Self {
        Self {
            device_url: "https://id.twitch.tv/oauth2/device".to_string(),
            token_url: "https://id.twitch.tv/oauth2/token".to_string(),
            users_url: "https://api.twitch.tv/helix/users".to_string(),
            eventsub_url: "https://api.twitch.tv/helix/eventsub/subscriptions".to_string(),
            redemptions_url:
                "https://api.twitch.tv/helix/channel_points/custom_rewards/redemptions".to_string(),
            custom_rewards_url:
                "https://api.twitch.tv/helix/channel_points/custom_rewards".to_string(),
        }
    }
}

/// Response from `POST https://id.twitch.tv/oauth2/device`.
#[derive(Debug, Clone, Deserialize)]
pub struct TwitchDeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    #[serde(default = "default_device_expires")]
    pub expires_in: u64,
    #[serde(default = "default_device_interval")]
    pub interval: u64,
}

fn default_device_expires() -> u64 {
    1800
}

fn default_device_interval() -> u64 {
    5
}

/// Result of a single poll against `POST https://id.twitch.tv/oauth2/token` for Device Code Flow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TwitchDevicePollResult {
    Pending,
    SlowDown,
    Authorized {
        access_token: String,
        refresh_token: String,
        expires_in: i64,
    },
    Denied,
    Expired,
    Error(String),
}

/// Start Twitch OAuth2 Device Code login (no `client_secret` required).
pub async fn request_device_code(
    http: &Client,
    device_url: &str,
    client_id: &str,
    scopes: &str,
) -> Result<TwitchDeviceCode, String> {
    let cid = client_id.trim();
    if cid.is_empty() {
        return Err("Enter your Twitch Client ID first.".to_string());
    }
    let resp = http
        .post(device_url)
        .form(&[("client_id", cid), ("scopes", scopes)])
        .send()
        .await
        .map_err(|e| format!("Failed to start Twitch login: {e}"))?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(format!(
            "Twitch login start failed (HTTP {status}): {}",
            truncate_error(&body)
        ));
    }

    resp.json::<TwitchDeviceCode>()
        .await
        .map_err(|e| format!("Invalid Twitch device code response: {e}"))
}

/// Poll Twitch's token endpoint once during Device Code Flow.
pub async fn poll_device_code(
    http: &Client,
    token_url: &str,
    client_id: &str,
    device_code: &str,
) -> TwitchDevicePollResult {
    let resp = match http
        .post(token_url)
        .form(&[
            ("client_id", client_id.trim()),
            ("device_code", device_code),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ])
        .send()
        .await
    {
        Ok(r) => r,
        Err(err) => return TwitchDevicePollResult::Error(format!("Network error: {err}")),
    };

    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if status.is_success() {
        match serde_json::from_str::<TwitchTokenResponse>(&body) {
            Ok(tok) => {
                let refresh = tok.refresh_token.unwrap_or_default();
                if refresh.trim().is_empty() {
                    return TwitchDevicePollResult::Error(
                        "Twitch did not return a refresh token".to_string(),
                    );
                }
                return TwitchDevicePollResult::Authorized {
                    access_token: tok.access_token,
                    refresh_token: refresh,
                    expires_in: tok.expires_in.unwrap_or(3600).max(60),
                };
            }
            Err(err) => {
                return TwitchDevicePollResult::Error(format!(
                    "Invalid Twitch token response: {err}"
                ));
            }
        }
    }

    parse_device_poll_error(&body)
}

/// Parse an error body returned by Twitch's token endpoint during Device Code polling.
/// Handles both standard OAuth `{"error": "..."}` and Twitch's `{"message": "..."}` format.
pub fn parse_device_poll_error(body: &str) -> TwitchDevicePollResult {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
        let code = v
            .get("error")
            .and_then(serde_json::Value::as_str)
            .or_else(|| v.get("message").and_then(serde_json::Value::as_str))
            .unwrap_or("")
            .to_ascii_lowercase();

        match code.as_str() {
            "authorization_pending" => return TwitchDevicePollResult::Pending,
            "slow_down" => return TwitchDevicePollResult::SlowDown,
            "access_denied" => return TwitchDevicePollResult::Denied,
            "expired_token" | "invalid device code" => return TwitchDevicePollResult::Expired,
            _ => {}
        }
    }
    TwitchDevicePollResult::Error(format!(
        "Twitch login error: {}",
        truncate_error(body)
    ))
}

/// Validate that a browser verification URL is strictly `https://` on `twitch.tv`.
pub fn is_safe_twitch_url(raw: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(raw.trim()) else {
        return false;
    };
    if url.scheme() != "https" {
        return false;
    }
    matches!(
        url.host_str().map(|h| h.to_ascii_lowercase()).as_deref(),
        Some("twitch.tv") | Some("www.twitch.tv") | Some("id.twitch.tv")
    )
}

/// Callback interface to persist rotated Twitch refresh tokens into SQLite.
#[async_trait]
pub trait TwitchRefreshTokenStore: Send + Sync {
    async fn persist_refresh_token(&self, new_refresh_token: &str) -> Result<(), String>;
}

struct TokenState {
    access_token: Option<String>,
    refresh_token: String,
    expires_at_epoch: i64,
}

/// Silent background OAuth2 `refresh_token` manager for Twitch Helix & IRC.
pub struct TwitchTokenManager {
    http: Client,
    client_id: String,
    client_secret: String,
    endpoints: TwitchAuthEndpoints,
    token_store: Option<Arc<dyn TwitchRefreshTokenStore>>,
    state: Mutex<TokenState>,
}

impl TwitchTokenManager {
    pub fn new(
        creds: TwitchCredentials,
        endpoints: TwitchAuthEndpoints,
        token_store: Option<Arc<dyn TwitchRefreshTokenStore>>,
    ) -> Result<Self, String> {
        let http = Client::builder()
            .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
            .user_agent(concat!("SpottyPlaylist/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| format!("Failed to build Twitch HTTP client: {e}"))?;

        Ok(Self {
            http,
            client_id: creds.client_id.trim().to_string(),
            client_secret: creds.client_secret.expose().trim().to_string(),
            endpoints,
            token_store,
            state: Mutex::new(TokenState {
                access_token: None,
                refresh_token: creds.refresh_token.expose().trim().to_string(),
                expires_at_epoch: 0,
            }),
        })
    }

    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    pub fn endpoints(&self) -> &TwitchAuthEndpoints {
        &self.endpoints
    }

    pub fn http(&self) -> &Client {
        &self.http
    }

    /// Pre-seed a freshly obtained OAuth `access_token` so we don't needlessly burn
    /// a one-time-use public `refresh_token` immediately after login.
    pub async fn seed_access_token(&self, access_token: String, expires_in_secs: i64) {
        let now = chrono::Utc::now().timestamp();
        let mut guard = self.state.lock().await;
        guard.access_token = Some(access_token);
        guard.expires_at_epoch = now + expires_in_secs.max(60);
    }

    /// Return a valid access token, refreshing silently if expired or forced.
    pub async fn get_access_token(&self, force_refresh: bool) -> Result<String, String> {
        let now = chrono::Utc::now().timestamp();
        let mut guard = self.state.lock().await;

        if !force_refresh {
            if let Some(tok) = &guard.access_token {
                if guard.expires_at_epoch > now + 60 {
                    return Ok(tok.clone());
                }
            }
        }

        if self.client_id.is_empty() || guard.refresh_token.is_empty() {
            return Err("Twitch account is not connected yet.".to_string());
        }

        // Public clients (Device Code Flow) omit `client_secret`; confidential clients include it.
        let mut params: Vec<(&str, &str)> = vec![
            ("client_id", self.client_id.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", guard.refresh_token.as_str()),
        ];
        if !self.client_secret.is_empty() {
            params.push(("client_secret", self.client_secret.as_str()));
        }

        let resp = self
            .http
            .post(&self.endpoints.token_url)
            .form(&params)
            .send()
            .await
            .map_err(|e| format!("Twitch token refresh request failed: {e}"))?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            if body.to_ascii_lowercase().contains("invalid refresh token") {
                return Err(
                    "Twitch session expired (invalid refresh token). Click Sign Out, then Sign in with Twitch again."
                        .to_string(),
                );
            }
            return Err(format!(
                "Twitch token refresh failed (HTTP {status}): {}",
                truncate_error(&body)
            ));
        }

        let payload: TwitchTokenResponse = resp
            .json()
            .await
            .map_err(|e| format!("Invalid Twitch token response: {e}"))?;

        guard.access_token = Some(payload.access_token.clone());
        let ttl = payload.expires_in.unwrap_or(3600).max(60);
        guard.expires_at_epoch = now + ttl;

        if let Some(rotated) = payload.refresh_token {
            let trimmed = rotated.trim();
            if !trimmed.is_empty() && trimmed != guard.refresh_token {
                guard.refresh_token = trimmed.to_string();
                if let Some(store) = &self.token_store {
                    if let Err(err) = store.persist_refresh_token(trimmed).await {
                        warn!(error = %err, "failed to persist rotated Twitch refresh token");
                    } else {
                        info!("persisted rotated Twitch refresh token");
                    }
                }
            }
        }

        Ok(payload.access_token)
    }

    /// Validate credentials via `GET /helix/users` and return `(broadcaster_id, login)`.
    pub async fn validate_credentials(&self) -> Result<(String, String), String> {
        let token = self.get_access_token(false).await?;
        let resp = self
            .http
            .get(&self.endpoints.users_url)
            .header("Client-Id", &self.client_id)
            .bearer_auth(&token)
            .send()
            .await
            .map_err(|e| format!("Twitch user lookup failed: {e}"))?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(format!(
                "Twitch user lookup failed (HTTP {status}): {}",
                truncate_error(&body)
            ));
        }

        let users: TwitchUsersResponse = resp
            .json()
            .await
            .map_err(|e| format!("Invalid Twitch users response: {e}"))?;
        let first = users
            .data
            .into_iter()
            .next()
            .ok_or_else(|| "Twitch returned no user for this token".to_string())?;

        Ok((first.id, first.login))
    }

    /// Update a Twitch Channel Points redemption status (`"FULFILLED"` or `"CANCELED"`).
    pub async fn update_redemption_status(
        &self,
        broadcaster_id: &str,
        reward_id: &str,
        redemption_id: &str,
        status: &str,
    ) -> Result<(), String> {
        let token = self.get_access_token(false).await?;
        let body = serde_json::json!({ "status": status });

        let resp = self
            .http
            .patch(&self.endpoints.redemptions_url)
            .query(&[
                ("broadcaster_id", broadcaster_id),
                ("reward_id", reward_id),
                ("id", redemption_id),
            ])
            .header("Client-Id", &self.client_id)
            .bearer_auth(&token)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("Twitch redemption update failed: {e}"))?;

        if !resp.status().is_success() {
            let code = resp.status();
            let err_body = resp.text().await.unwrap_or_default();
            return Err(format!(
                "Twitch redemption status update failed (HTTP {code}): {}",
                truncate_error(&err_body)
            ));
        }
        Ok(())
    }

    /// Fetch the broadcaster's Channel Points custom rewards for one-click assignment.
    pub async fn list_custom_rewards(
        &self,
        broadcaster_id: &str,
    ) -> Result<Vec<TwitchCustomReward>, String> {
        let bid = broadcaster_id.trim();
        if bid.is_empty() {
            return Err("Broadcaster ID is missing — sign in with Twitch first.".to_string());
        }
        let token = self.get_access_token(false).await?;
        let resp = self
            .http
            .get(&self.endpoints.custom_rewards_url)
            .query(&[("broadcaster_id", bid)])
            .header("Client-Id", &self.client_id)
            .bearer_auth(&token)
            .send()
            .await
            .map_err(|e| format!("Failed to fetch Twitch rewards: {e}"))?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            if status == reqwest::StatusCode::FORBIDDEN {
                return Err(format!(
                    "Cannot list rewards (HTTP 403) — Channel Points require a Twitch Affiliate/Partner account. Details: {}",
                    truncate_error(&body)
                ));
            }
            return Err(format!(
                "Failed to fetch Twitch rewards (HTTP {status}): {}",
                truncate_error(&body)
            ));
        }
        parse_custom_rewards_json(&body)
    }
}

/// Parse Twitch Helix `GET /channel_points/custom_rewards` JSON response.
pub fn parse_custom_rewards_json(raw_json: &str) -> Result<Vec<TwitchCustomReward>, String> {
    let parsed: TwitchRewardsResponse =
        serde_json::from_str(raw_json).map_err(|e| format!("Invalid Twitch rewards JSON: {e}"))?;
    Ok(parsed
        .data
        .into_iter()
        .map(|r| TwitchCustomReward {
            id: r.id,
            title: r.title,
            cost: r.cost,
            is_user_input_required: r.is_user_input_required,
            is_enabled: r.is_enabled,
        })
        .collect())
}

#[derive(Deserialize)]
struct TwitchRewardsResponse {
    #[serde(default)]
    data: Vec<TwitchRewardDto>,
}

#[derive(Deserialize)]
struct TwitchRewardDto {
    id: String,
    title: String,
    #[serde(default)]
    cost: i64,
    #[serde(default)]
    is_user_input_required: bool,
    #[serde(default)]
    is_enabled: bool,
}

#[derive(Deserialize)]
struct TwitchTokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<i64>,
}

#[derive(Deserialize)]
struct TwitchUsersResponse {
    data: Vec<TwitchUserDto>,
}

#[derive(Deserialize)]
struct TwitchUserDto {
    id: String,
    login: String,
}

fn truncate_error(raw: &str) -> String {
    raw.chars().take(160).collect()
}
