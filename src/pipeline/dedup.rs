use std::sync::OnceLock;

use regex::Regex;
use sqlx::SqlitePool;

use crate::db::{cache_repo, history_repo};
use crate::error::DbError;
use crate::types::{DuplicateReason, SensitivityPreset, TrackMetadata};

/// Result describing an existing track that triggered duplicate detection.
#[derive(Debug, Clone, PartialEq)]
pub struct DuplicateMatch {
    pub reason: DuplicateReason,
    /// Present when matched against `track_history`; `None` when matched only in `playlist_items_cache`.
    pub matched_history_id: Option<i64>,
    pub matched_track_id: String,
    pub matched_isrc: Option<String>,
    pub matched_title: String,
    pub matched_artist: String,
    pub similarity_score: f64,
}

fn bracket_edition_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        // Strip common edition/mastering noise in (...) or [...] while preserving
        // meaningful variants like Live, Acoustic, or Remix.
        Regex::new(
            r"(?i)[\(\[]\s*(?:(?:19|20)\d{2}\s+)?(?:remaster(?:ed)?(?:\s+(?:19|20)\d{2})?|deluxe(?:\s+edition)?|expanded(?:\s+edition)?|explicit|clean|single\s+version|album\s+version|radio\s+edit|bonus\s+track|mono|stereo|(?:feat|ft)\.?\s+[^\)\]]+)\s*[\)\]]",
        )
        .expect("compiled bracket edition regex must be valid")
    })
}

fn dash_edition_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)\s*-\s*(?:(?:19|20)\d{2}\s+)?(?:remaster(?:ed)?(?:\s+(?:19|20)\d{2})?|deluxe(?:\s+edition)?|single\s+version|radio\s+edit|bonus\s+track|mono|stereo)\s*$",
        )
        .expect("compiled dash edition regex must be valid")
    })
}

fn punct_and_space_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"[^\p{L}\p{N}\s]+").expect("compiled punctuation regex must be valid")
    })
}

/// Normalize a track's `title` and `primary_artist` into a canonical dedup key:
/// `"{norm_title}::{norm_primary_artist}"`.
///
/// - Lowercases Unicode text.
/// - In `BALANCED` and `LENIENT` modes, strips edition/remaster/feat noise while keeping
///   meaningful variants (`Live`, `Acoustic`, `Remix`) distinct.
/// - Replaces `&` with `and`, removes punctuation, and collapses whitespace.
pub fn normalize_title_artist(
    title: &str,
    primary_artist: &str,
    preset: SensitivityPreset,
) -> String {
    let norm_title = normalize_fragment(title, preset != SensitivityPreset::Strict);
    let norm_artist = normalize_fragment(primary_artist, false);
    format!("{norm_title}::{norm_artist}")
}

fn normalize_fragment(raw: &str, strip_edition_noise: bool) -> String {
    let mut s = raw.to_lowercase();
    if strip_edition_noise {
        s = bracket_edition_regex().replace_all(&s, " ").to_string();
        s = dash_edition_regex().replace_all(&s, " ").to_string();
    }
    s = s.replace('&', " and ");
    s = punct_and_space_regex().replace_all(&s, " ").to_string();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Run the 3-tier per-playlist duplicate check against both `track_history`
/// (`ADDED` / `PENDING_APPROVAL`) and `playlist_items_cache` (when `check_live_cache == true`).
pub async fn check_duplicate(
    pool: &SqlitePool,
    target_playlist_id: &str,
    candidate: &TrackMetadata,
    preset: SensitivityPreset,
    check_live_cache: bool,
    fuzzy_threshold: f64,
) -> Result<Option<DuplicateMatch>, DbError> {
    // Tier 1: Exact Spotify track_id
    if let Some(hit) =
        history_repo::find_active_by_track_id(pool, target_playlist_id, &candidate.track_id).await?
    {
        return Ok(Some(DuplicateMatch {
            reason: DuplicateReason::ExactTrackId,
            matched_history_id: Some(hit.id),
            matched_track_id: hit.track_id,
            matched_isrc: hit.isrc,
            matched_title: hit.title,
            matched_artist: hit.primary_artist,
            similarity_score: 1.0,
        }));
    }
    if check_live_cache {
        if let Some(hit) =
            cache_repo::find_item_by_track_id(pool, target_playlist_id, &candidate.track_id).await?
        {
            return Ok(Some(DuplicateMatch {
                reason: DuplicateReason::ExactTrackId,
                matched_history_id: None,
                matched_track_id: hit.track_id,
                matched_isrc: hit.isrc,
                matched_title: hit.title,
                matched_artist: hit.primary_artist,
                similarity_score: 1.0,
            }));
        }
    }

    // Tier 2: ISRC match (skipped gracefully when candidate has no ISRC)
    if let Some(isrc) = candidate.isrc.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(hit) =
            history_repo::find_active_by_isrc(pool, target_playlist_id, isrc).await?
        {
            return Ok(Some(DuplicateMatch {
                reason: DuplicateReason::IsrcMatch,
                matched_history_id: Some(hit.id),
                matched_track_id: hit.track_id,
                matched_isrc: hit.isrc,
                matched_title: hit.title,
                matched_artist: hit.primary_artist,
                similarity_score: 1.0,
            }));
        }
        if check_live_cache {
            if let Some(hit) =
                cache_repo::find_item_by_isrc(pool, target_playlist_id, isrc).await?
            {
                return Ok(Some(DuplicateMatch {
                    reason: DuplicateReason::IsrcMatch,
                    matched_history_id: None,
                    matched_track_id: hit.track_id,
                    matched_isrc: hit.isrc,
                    matched_title: hit.title,
                    matched_artist: hit.primary_artist,
                    similarity_score: 1.0,
                }));
            }
        }
    }

    // Tier 3: Normalized title + primary artist (disabled in STRICT mode)
    if preset == SensitivityPreset::Strict {
        return Ok(None);
    }

    let norm_key = normalize_title_artist(&candidate.title, &candidate.primary_artist, preset);

    if let Some(hit) =
        history_repo::find_active_by_normalized_key(pool, target_playlist_id, &norm_key).await?
    {
        return Ok(Some(DuplicateMatch {
            reason: DuplicateReason::TitleArtistMatch,
            matched_history_id: Some(hit.id),
            matched_track_id: hit.track_id,
            matched_isrc: hit.isrc,
            matched_title: hit.title,
            matched_artist: hit.primary_artist,
            similarity_score: 1.0,
        }));
    }
    if check_live_cache {
        if let Some(hit) =
            cache_repo::find_item_by_normalized_key(pool, target_playlist_id, &norm_key).await?
        {
            return Ok(Some(DuplicateMatch {
                reason: DuplicateReason::TitleArtistMatch,
                matched_history_id: None,
                matched_track_id: hit.track_id,
                matched_isrc: hit.isrc,
                matched_title: hit.title,
                matched_artist: hit.primary_artist,
                similarity_score: 1.0,
            }));
        }
    }

    // In LENIENT mode, run pure-Rust Jaro-Winkler fuzzy matching as a final check.
    if preset == SensitivityPreset::Lenient {
        let threshold = fuzzy_threshold.clamp(0.5, 1.0);
        let mut best: Option<DuplicateMatch> = None;

        for hit in history_repo::list_active_for_playlist(pool, target_playlist_id).await? {
            let score = jaro_winkler(&norm_key, &hit.normalized_title_artist);
            if score >= threshold
                && best.as_ref().map(|b| score > b.similarity_score).unwrap_or(true)
            {
                best = Some(DuplicateMatch {
                    reason: DuplicateReason::TitleArtistMatch,
                    matched_history_id: Some(hit.id),
                    matched_track_id: hit.track_id,
                    matched_isrc: hit.isrc,
                    matched_title: hit.title,
                    matched_artist: hit.primary_artist,
                    similarity_score: score,
                });
            }
        }

        if check_live_cache {
            for hit in cache_repo::list_items_for_playlist(pool, target_playlist_id).await? {
                let score = jaro_winkler(&norm_key, &hit.normalized_title_artist);
                if score >= threshold
                    && best.as_ref().map(|b| score > b.similarity_score).unwrap_or(true)
                {
                    best = Some(DuplicateMatch {
                        reason: DuplicateReason::TitleArtistMatch,
                        matched_history_id: None,
                        matched_track_id: hit.track_id,
                        matched_isrc: hit.isrc,
                        matched_title: hit.title,
                        matched_artist: hit.primary_artist,
                        similarity_score: score,
                    });
                }
            }
        }

        return Ok(best);
    }

    Ok(None)
}

/// Pure-Rust Jaro-Winkler similarity score in `0.0..=1.0`.
pub fn jaro_winkler(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    if a_chars.is_empty() || b_chars.is_empty() {
        return 0.0;
    }

    let match_distance = (a_chars.len().max(b_chars.len()) / 2).saturating_sub(1);
    let mut a_matched = vec![false; a_chars.len()];
    let mut b_matched = vec![false; b_chars.len()];

    let mut matches = 0_usize;
    for (i, &ac) in a_chars.iter().enumerate() {
        let start = i.saturating_sub(match_distance);
        let end = (i + match_distance + 1).min(b_chars.len());
        for j in start..end {
            if !b_matched[j] && ac == b_chars[j] {
                a_matched[i] = true;
                b_matched[j] = true;
                matches += 1;
                break;
            }
        }
    }

    if matches == 0 {
        return 0.0;
    }

    let mut transpositions = 0_usize;
    let mut k = 0_usize;
    for (i, &ac) in a_chars.iter().enumerate() {
        if !a_matched[i] {
            continue;
        }
        while !b_matched[k] {
            k += 1;
        }
        if ac != b_chars[k] {
            transpositions += 1;
        }
        k += 1;
    }

    let m = matches as f64;
    let jaro = (m / a_chars.len() as f64
        + m / b_chars.len() as f64
        + (m - (transpositions as f64 / 2.0)) / m)
        / 3.0;

    let prefix_len = a_chars
        .iter()
        .zip(b_chars.iter())
        .take(4)
        .take_while(|(ac, bc)| ac == bc)
        .count();

    (jaro + (prefix_len as f64 * 0.1 * (1.0 - jaro))).clamp(0.0, 1.0)
}
