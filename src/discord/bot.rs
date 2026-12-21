use std::time::Duration;

use serenity::http::Http;
use serenity::prelude::{Client, EventHandler, GatewayIntents};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::error::DiscordError;
use crate::types::{DiscordConnectionState, SecretString, StatusSnapshot};

/// Minimal gateway intents required for Community Playlist Manager.
///
/// NOTE: `MESSAGE_CONTENT` is a privileged intent and must be enabled in the
/// Discord Developer Portal so the bot can read Spotify URLs and `!prefix` tags.
pub fn required_intents() -> GatewayIntents {
    GatewayIntents::GUILDS | GatewayIntents::GUILD_MESSAGES | GatewayIntents::MESSAGE_CONTENT
}

/// Validate a Discord bot token over REST (`GET /users/@me`) without opening a gateway shard.
/// Returns the bot's username on success.
pub async fn validate_token(token: &SecretString) -> Result<String, DiscordError> {
    if token.is_empty() {
        return Err(DiscordError::MissingToken);
    }

    let http = Http::new(token.expose());
    let me = http
        .get_current_user()
        .await
        .map_err(|e| DiscordError::Http(e.to_string()))?;
    Ok(me.name.clone())
}

/// Background Discord worker wrapper supporting any Serenity [`EventHandler`]
/// and graceful `CancellationToken` shutdown.
pub struct DiscordWorker {
    token: SecretString,
    status_tx: watch::Sender<StatusSnapshot>,
}

impl DiscordWorker {
    pub fn new(token: SecretString, status_tx: watch::Sender<StatusSnapshot>) -> Self {
        Self { token, status_tx }
    }

    /// Connect to the Discord gateway using `rustls_backend` and run until `cancel` is triggered.
    pub async fn run_with_handler<H>(
        self,
        handler: H,
        cancel: CancellationToken,
    ) -> Result<(), DiscordError>
    where
        H: EventHandler + 'static,
    {
        if self.token.is_empty() {
            self.status_tx.send_modify(|s| {
                s.discord = DiscordConnectionState::NotConfigured;
            });
            return Err(DiscordError::MissingToken);
        }

        self.status_tx.send_modify(|s| {
            s.discord = DiscordConnectionState::Connecting;
        });

        let mut client = Client::builder(self.token.expose(), required_intents())
            .event_handler(handler)
            .await
            .map_err(|e| DiscordError::Serenity(Box::new(e)))?;

        let shard_manager = client.shard_manager.clone();
        let run_result = tokio::select! {
            res = client.start() => Some(res),
            _ = cancel.cancelled() => {
                info!("shutting down Discord shard manager");
                if tokio::time::timeout(Duration::from_secs(2), shard_manager.shutdown_all())
                    .await
                    .is_err()
                {
                    warn!("Discord shard manager shutdown timed out after 2s");
                }
                None
            }
        };

        match run_result {
            None | Some(Ok(())) => {
                self.status_tx.send_modify(|s| {
                    s.discord = DiscordConnectionState::Disconnected;
                });
                Ok(())
            }
            Some(Err(err)) => {
                let msg = err.to_string();
                warn!(error = %msg, "Discord gateway exited with error");
                self.status_tx.send_modify(|s| {
                    s.discord = DiscordConnectionState::AuthError(msg.clone());
                });
                Err(DiscordError::Serenity(Box::new(err)))
            }
        }
    }
}
