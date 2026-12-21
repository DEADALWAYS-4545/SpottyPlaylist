use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use reqwest::Client;
use tokio::sync::Mutex;
use tokio::time::Instant;
use tracing::{debug, warn};

use crate::error::SpotifyError;
use crate::spotify::models::{OAuthErrorResponse, TokenResponse};
use crate::types::{SecretString, SpotifyCredentials};

/// Refresh access tokens 60 seconds before Spotify's reported expiry.
const EXPIRY_SKEW: Duration = Duration::from_secs(60);

/// Decoupled callback trait so `spotify` can atomically persist rotated `refresh_token`
/// values without depending directly on `db`.
#[async_trait]
pub trait RefreshTokenStore: Send + Sync {
    async fn persist_refresh_token(&self, new_refresh_token: &str) -> Result<(), String>;
}

struct TokenState {
    access_token: Option<String>,
    expires_at: Option<Instant>,
    refresh_token: SecretString,
}

/// Thread-safe silent background OAuth token manager.
///
/// Coalesces concurrent refreshes behind an async [`Mutex`] and persists rotated
/// `refresh_token` values immediately before releasing the lock.
pub struct SpotifyTokenManager {
    http: Client,
    token_url: String,
    client_id: String,
    client_secret: SecretString,
    state: Mutex<TokenState>,
    refresh_store: Option<Arc<dyn RefreshTokenStore>>,
}

impl SpotifyTokenManager {
    pub fn new(
        http: Client,
        token_url: String,
        credentials: SpotifyCredentials,
        refresh_store: Option<Arc<dyn RefreshTokenStore>>,
    ) -> Result<Self, SpotifyError> {
        if !credentials.is_complete() {
            return Err(SpotifyError::MissingCredentials(
                "client_id, client_secret, and refresh_token are all required".to_string(),
            ));
        }

        Ok(Self {
            http,
            token_url,
            client_id: credentials.client_id,
            client_secret: credentials.client_secret,
            state: Mutex::new(TokenState {
                access_token: None,
                expires_at: None,
                refresh_token: credentials.refresh_token,
            }),
            refresh_store,
        })
    }

    /// Return a valid access token, refreshing silently in the background if expired or near expiry.
    pub async fn get_access_token(&self) -> Result<String, SpotifyError> {
        let mut guard = self.state.lock().await;
        if let (Some(token), Some(expires_at)) = (&guard.access_token, guard.expires_at) {
            if Instant::now() + EXPIRY_SKEW < expires_at {
                return Ok(token.clone());
            }
        }
        self.refresh_locked(&mut guard).await
    }

    /// Force a refresh after receiving HTTP `401 Unauthorized`.
    /// If another concurrent caller already refreshed past `failed_token`, returns that new token
    /// without issuing a redundant request.
    pub async fn force_refresh(&self, failed_token: &str) -> Result<String, SpotifyError> {
        let mut guard = self.state.lock().await;
        if let (Some(current), Some(expires_at)) = (&guard.access_token, guard.expires_at) {
            if current != failed_token && Instant::now() + EXPIRY_SKEW < expires_at {
                return Ok(current.clone());
            }
        }
        self.refresh_locked(&mut guard).await
    }

    async fn refresh_locked(&self, guard: &mut TokenState) -> Result<String, SpotifyError> {
        debug!("refreshing Spotify access token silently via refresh_token grant");

        let basic_raw = format!("{}:{}", self.client_id, self.client_secret.expose());
        let auth_header = format!("Basic {}", BASE64.encode(basic_raw.as_bytes()));

        let params = [
            ("grant_type", "refresh_token"),
            ("refresh_token", guard.refresh_token.expose()),
        ];

        let response = self
            .http
            .post(&self.token_url)
            .header(reqwest::header::AUTHORIZATION, auth_header)
            .form(&params)
            .send()
            .await?;

        let status = response.status();
        let body = response.text().await?;

        if !status.is_success() {
            if let Ok(oauth_err) = serde_json::from_str::<OAuthErrorResponse>(&body) {
                let desc = oauth_err.error_description.unwrap_or_default();
                if oauth_err.error == "invalid_grant" || status.as_u16() == 401 {
                    return Err(SpotifyError::AuthExpired(format!(
                        "{} {}",
                        oauth_err.error,
                        desc.trim()
                    )));
                }
                return Err(SpotifyError::Api {
                    status: status.as_u16(),
                    message: format!("{} {}", oauth_err.error, desc.trim()),
                });
            }
            return Err(SpotifyError::Api {
                status: status.as_u16(),
                message: "Spotify token exchange failed".to_string(),
            });
        }

        let token_resp: TokenResponse = serde_json::from_str(&body)?;
        let expires_in = token_resp.expires_in.max(60);
        guard.expires_at = Some(Instant::now() + Duration::from_secs(expires_in));
        guard.access_token = Some(token_resp.access_token.clone());

        // Handle Spotify refresh_token rotation atomically.
        if let Some(rotated) = token_resp.refresh_token {
            let trimmed = rotated.trim();
            if !trimmed.is_empty() && trimmed != guard.refresh_token.expose() {
                if let Some(store) = &self.refresh_store {
                    if let Err(err) = store.persist_refresh_token(trimmed).await {
                        warn!("failed to persist rotated Spotify refresh_token: {err}");
                        return Err(SpotifyError::TokenPersist(err));
                    }
                }
                guard.refresh_token = SecretString::new(trimmed.to_string());
                debug!("Spotify refresh_token rotated and persisted");
            }
        }

        Ok(token_resp.access_token)
    }
}
