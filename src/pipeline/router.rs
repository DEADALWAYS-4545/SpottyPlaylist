use std::collections::HashSet;

use crate::types::{RoutingMode, RoutingRule};

/// A resolved destination playlist from routing rule evaluation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteTarget {
    pub rule_id: i64,
    pub target_playlist_id: String,
    pub target_playlist_name: String,
    pub matched_prefix: Option<String>,
    pub used_fallback: bool,
}

/// Result of matching a message's channel and optional prefix against `routing_rules`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteOutcome {
    /// One or more unique target playlists matched.
    Matched(Vec<RouteTarget>),
    /// Channel has `PREFIX` rules, no tag matched, and no fallback rule is configured.
    NoPrefixMatch { attempted_prefix: Option<String> },
    /// Channel has no enabled routing rules at all.
    NoRulesForChannel,
}

/// Evaluate enabled routing rules for a single Discord channel.
///
/// Evaluation order (matching `docs/SPOTIFY_AND_DISCORD.md`):
/// 1. If any enabled `PREFIX` rules exist for this channel:
///    - Match exact case-insensitive prefix rules (supports prefix-to-multiple-playlists mirroring).
///    - Otherwise fall back to enabled `is_fallback = true` rule(s).
///    - Otherwise return `NoPrefixMatch`.
/// 2. Else if enabled `BROADCAST` rules exist: target **all** enabled broadcast playlists.
/// 3. Else if enabled `ONE_TO_ONE` rules exist: target the highest-priority enabled rule.
/// 4. Deduplicate `target_playlist_id` values preserving order.
pub fn resolve_routes(rules: &[RoutingRule], extracted_prefix: Option<&str>) -> RouteOutcome {
    let mut enabled: Vec<&RoutingRule> = rules.iter().filter(|r| r.enabled).collect();
    if enabled.is_empty() {
        return RouteOutcome::NoRulesForChannel;
    }

    enabled.sort_by_key(|r| (r.priority, r.id));

    let prefix_rules: Vec<&RoutingRule> = enabled
        .iter()
        .copied()
        .filter(|r| r.rule_mode == RoutingMode::Prefix)
        .collect();

    if !prefix_rules.is_empty() {
        let norm_input = extracted_prefix.map(|p| p.trim().to_lowercase());

        if let Some(ref tag) = norm_input {
            let exact: Vec<&RoutingRule> = prefix_rules
                .iter()
                .copied()
                .filter(|r| {
                    !r.is_fallback
                        && r.prefix
                            .as_deref()
                            .map(|p| p.trim().to_lowercase() == *tag)
                            .unwrap_or(false)
                })
                .collect();

            if !exact.is_empty() {
                return RouteOutcome::Matched(dedup_targets(exact, Some(tag.clone()), false));
            }
        }

        let fallbacks: Vec<&RoutingRule> = prefix_rules
            .iter()
            .copied()
            .filter(|r| r.is_fallback)
            .collect();

        if !fallbacks.is_empty() {
            return RouteOutcome::Matched(dedup_targets(fallbacks, norm_input, true));
        }

        return RouteOutcome::NoPrefixMatch {
            attempted_prefix: norm_input,
        };
    }

    let broadcast_rules: Vec<&RoutingRule> = enabled
        .iter()
        .copied()
        .filter(|r| r.rule_mode == RoutingMode::Broadcast)
        .collect();

    if !broadcast_rules.is_empty() {
        return RouteOutcome::Matched(dedup_targets(broadcast_rules, None, false));
    }

    let one_to_one: Vec<&RoutingRule> = enabled
        .into_iter()
        .filter(|r| r.rule_mode == RoutingMode::OneToOne)
        .take(1)
        .collect();

    if !one_to_one.is_empty() {
        return RouteOutcome::Matched(dedup_targets(one_to_one, None, false));
    }

    RouteOutcome::NoRulesForChannel
}

fn dedup_targets(
    rules: Vec<&RoutingRule>,
    matched_prefix: Option<String>,
    used_fallback: bool,
) -> Vec<RouteTarget> {
    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    for r in rules {
        if seen.insert(r.target_playlist_id.clone()) {
            targets.push(RouteTarget {
                rule_id: r.id,
                target_playlist_id: r.target_playlist_id.clone(),
                target_playlist_name: if r.target_playlist_name.trim().is_empty() {
                    r.target_playlist_id.clone()
                } else {
                    r.target_playlist_name.clone()
                },
                matched_prefix: matched_prefix.clone(),
                used_fallback,
            });
        }
    }
    targets
}
