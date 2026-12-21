use std::collections::HashSet;
use std::sync::OnceLock;

use regex::Regex;

/// Safety cap on how many distinct Spotify track links are processed from a single Discord message.
pub const MAX_LINKS_PER_MESSAGE: usize = 10;

/// Parsed Spotify track reference extracted from Discord message text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTrack {
    /// 22-character base-62 Spotify track ID.
    pub track_id: String,
    /// Canonical `spotify:track:<id>` URI.
    pub track_uri: String,
    /// Canonical `https://open.spotify.com/track/<id>` URL (query parameters stripped).
    pub canonical_url: String,
    /// Original URL/URI substring as posted in Discord (kept strictly local for audit).
    pub raw_match: String,
}

/// Extracted routing prefix and Spotify track links from a Discord message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMessage {
    /// Optional leading tag prefix (e.g., `"!rock"` or `"#chill"`), lowercased.
    pub prefix: Option<String>,
    /// Deduplicated tracks in order of appearance.
    pub tracks: Vec<ParsedTrack>,
}

fn track_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        // Matches:
        //   https://open.spotify.com/track/<22-char-id>[?si=...][#...]
        //   https://open.spotify.com/intl-xx/track/<22-char-id>[?si=...]
        //   spotify:track:<22-char-id>
        // Intentionally ignores spotify.link short URLs (deferred to Phase 4).
        Regex::new(
            r"(?i)(?:https?://open\.spotify\.com/(?:intl-[a-z]{2,5}/)?track/([A-Za-z0-9]{22})(?:[/?#][^\s>)\],.]*)?|spotify:track:([A-Za-z0-9]{22}))",
        )
        .expect("compiled Spotify track regex must be valid")
    })
}

/// Parse an optional leading prefix token and all Spotify track URLs/URIs from message text.
pub fn parse_message(content: &str, allow_multiple_links: bool) -> ParsedMessage {
    let prefix = extract_leading_prefix(content);
    let max_links = if allow_multiple_links {
        MAX_LINKS_PER_MESSAGE
    } else {
        1
    };

    let mut seen = HashSet::new();
    let mut tracks = Vec::new();

    for caps in track_regex().captures_iter(content) {
        let Some(full) = caps.get(0) else {
            continue;
        };
        let Some(id_match) = caps.get(1).or_else(|| caps.get(2)) else {
            continue;
        };

        let track_id = id_match.as_str().to_string();
        if !seen.insert(track_id.clone()) {
            continue;
        }

        tracks.push(ParsedTrack {
            track_uri: format!("spotify:track:{track_id}"),
            canonical_url: format!("https://open.spotify.com/track/{track_id}"),
            raw_match: full.as_str().to_string(),
            track_id,
        });

        if tracks.len() >= max_links {
            break;
        }
    }

    ParsedMessage { prefix, tracks }
}

/// Extract the leading tag prefix if the first whitespace-separated token starts with `!` or `#`
/// and contains at least one alphanumeric character after the sigil (avoiding bare `"!"` or URLs).
fn extract_leading_prefix(content: &str) -> Option<String> {
    let first = content.split_whitespace().next()?;
    if first.starts_with("http://") || first.starts_with("https://") {
        return None;
    }
    let rest = first.strip_prefix('!').or_else(|| first.strip_prefix('#'))?;
    if rest.is_empty() || !rest.chars().any(|c| c.is_alphanumeric()) {
        return None;
    }
    // Strip harmless trailing punctuation (e.g., `!rock:` or `!rock,`).
    let cleaned = first.trim_end_matches([':', ',', ';', '.']);
    if cleaned.len() < 2 {
        return None;
    }
    Some(cleaned.to_lowercase())
}
