use thiserror::Error;

/// Errors originating from the SQLite repository layer.
#[derive(Debug, Error)]
pub enum DbError {
    #[error("SQLite error: {0}")]
    Sqlx(#[from] sqlx::Error),

    #[error("database migration failed: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),

    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("secret protection error: {0}")]
    Secret(String),

    #[error("invalid enum value '{value}' for field '{field}'")]
    InvalidEnumValue {
        field: &'static str,
        value: String,
    },

    #[error("invalid Discord snowflake ID '{0}'")]
    InvalidSnowflake(String),

    #[error("could not resolve local application data directory")]
    DataDirUnavailable,

    #[error("approval queue item {0} was already resolved")]
    AlreadyResolved(i64),

    #[error("record not found: {0}")]
    NotFound(String),
}

/// Errors originating from the Spotify Web API client and token manager.
#[derive(Debug, Error)]
pub enum SpotifyError {
    #[error("HTTP transport error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("failed to parse Spotify API response: {0}")]
    Deserialization(#[from] serde_json::Error),

    #[error("Spotify authentication expired or revoked: {0}")]
    AuthExpired(String),

    #[error("Spotify credentials are incomplete: {0}")]
    MissingCredentials(String),

    #[error("Spotify rate limit exceeded (retry after {retry_after_secs}s)")]
    RateLimited { retry_after_secs: u64 },

    #[error("Spotify API returned HTTP {status}: {message}")]
    Api { status: u16, message: String },

    #[error("failed to persist rotated refresh_token: {0}")]
    TokenPersist(String),

    #[error("invalid Spotify track ID or URI: {0}")]
    InvalidTrackId(String),
}

/// Errors originating from the Discord bot worker skeleton.
#[derive(Debug, Error)]
pub enum DiscordError {
    #[error("Discord token is missing or empty")]
    MissingToken,

    #[error("Discord client error: {0}")]
    Serenity(#[from] Box<serenity::Error>),

    #[error("Discord HTTP error: {0}")]
    Http(String),
}

/// Errors originating from configuration validation.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("invalid configuration for '{key}': {reason}")]
    Invalid { key: String, reason: String },

    #[error("database error while loading configuration: {0}")]
    Db(#[from] DbError),
}

/// Top-level application error.
#[derive(Debug, Error)]
pub enum AppError {
    #[error(transparent)]
    Db(#[from] DbError),

    #[error(transparent)]
    Spotify(#[from] SpotifyError),

    #[error(transparent)]
    Discord(#[from] DiscordError),

    #[error(transparent)]
    Config(#[from] ConfigError),
}
