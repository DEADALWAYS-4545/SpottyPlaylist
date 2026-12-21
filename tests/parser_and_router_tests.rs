use spotty_playlist::config::{render_template, TemplateContext};
use spotty_playlist::discord::{is_authorized_approver, parse_approval_custom_id};
use spotty_playlist::pipeline::{
    parse_message, resolve_routes, RouteOutcome, MAX_LINKS_PER_MESSAGE,
};
use spotty_playlist::types::{RoutingMode, RoutingRule};

fn make_rule(
    id: i64,
    mode: RoutingMode,
    prefix: Option<&str>,
    is_fallback: bool,
    playlist_id: &str,
    playlist_name: &str,
    priority: i64,
) -> RoutingRule {
    RoutingRule {
        id,
        discord_guild_id: Some("100".to_string()),
        discord_channel_id: "200".to_string(),
        discord_channel_name: "music".to_string(),
        rule_mode: mode,
        prefix: prefix.map(ToString::to_string),
        is_fallback,
        target_playlist_id: playlist_id.to_string(),
        target_playlist_name: playlist_name.to_string(),
        priority,
        enabled: true,
        created_at: "2026-12-19T00:00:00Z".to_string(),
        updated_at: "2026-12-19T00:00:00Z".to_string(),
    }
}

#[test]
fn parses_spotify_urls_uris_prefixes_and_ignores_short_links() {
    let msg = "!Rock: check https://open.spotify.com/track/4iV5W9uYEdYUVa79Axb7Rh?si=abc123 \
               and https://open.spotify.com/intl-de/track/1301WleyT98MSxVHPZCA6M?utm=foo, \
               plus duplicate spotify:track:4iV5W9uYEdYUVa79Axb7Rh and short https://spotify.link/xyz999";

    let parsed = parse_message(msg, true);
    assert_eq!(parsed.prefix.as_deref(), Some("!rock"));
    assert_eq!(parsed.tracks.len(), 2);
    assert_eq!(parsed.tracks[0].track_id, "4iV5W9uYEdYUVa79Axb7Rh");
    assert_eq!(
        parsed.tracks[0].canonical_url,
        "https://open.spotify.com/track/4iV5W9uYEdYUVa79Axb7Rh"
    );
    assert_eq!(parsed.tracks[1].track_id, "1301WleyT98MSxVHPZCA6M");

    // Single-link mode keeps only the first track.
    let single = parse_message(msg, false);
    assert_eq!(single.tracks.len(), 1);

    // Leading bare URL is never misread as a prefix.
    let bare = parse_message("https://open.spotify.com/track/4iV5W9uYEdYUVa79Axb7Rh", true);
    assert_eq!(bare.prefix, None);
    assert_eq!(bare.tracks.len(), 1);

    // Multi-link spam cap enforced at MAX_LINKS_PER_MESSAGE.
    let many: String = (0..15)
        .map(|i| format!("spotify:track:TrackId{:015}", i))
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(parse_message(&many, true).tracks.len(), MAX_LINKS_PER_MESSAGE);
}

#[test]
fn routing_supports_one_to_one_broadcast_and_prefix_with_fallback() {
    // 1-to-1
    let one = vec![make_rule(1, RoutingMode::OneToOne, None, false, "pl_a", "A", 10)];
    match resolve_routes(&one, None) {
        RouteOutcome::Matched(t) => {
            assert_eq!(t.len(), 1);
            assert_eq!(t[0].target_playlist_id, "pl_a");
        }
        other => panic!("expected Matched, got {other:?}"),
    }

    // Broadcast (deduplicates accidental duplicate playlist target)
    let broadcast = vec![
        make_rule(1, RoutingMode::Broadcast, None, false, "pl_mix", "Mix", 10),
        make_rule(2, RoutingMode::Broadcast, None, false, "pl_radio", "Radio", 20),
        make_rule(3, RoutingMode::Broadcast, None, false, "pl_mix", "Mix Dup", 30),
    ];
    match resolve_routes(&broadcast, None) {
        RouteOutcome::Matched(t) => {
            let ids: Vec<&str> = t.iter().map(|x| x.target_playlist_id.as_str()).collect();
            assert_eq!(ids, vec!["pl_mix", "pl_radio"]);
        }
        other => panic!("expected Matched, got {other:?}"),
    }

    // Tag/prefix routing with fallback
    let prefix_rules = vec![
        make_rule(1, RoutingMode::Prefix, Some("!rock"), false, "pl_rock", "Rock", 10),
        make_rule(2, RoutingMode::Prefix, Some("!chill"), false, "pl_chill", "Chill", 20),
        make_rule(3, RoutingMode::Prefix, None, true, "pl_fb", "Fallback", 99),
    ];
    match resolve_routes(&prefix_rules, Some("!CHILL")) {
        RouteOutcome::Matched(t) => {
            assert_eq!(t[0].target_playlist_id, "pl_chill");
            assert!(!t[0].used_fallback);
        }
        other => panic!("expected chill match, got {other:?}"),
    }
    match resolve_routes(&prefix_rules, Some("!jazz")) {
        RouteOutcome::Matched(t) => {
            assert_eq!(t[0].target_playlist_id, "pl_fb");
            assert!(t[0].used_fallback);
        }
        other => panic!("expected fallback match, got {other:?}"),
    }

    // Prefix rules without fallback report NoPrefixMatch
    let no_fb = vec![make_rule(1, RoutingMode::Prefix, Some("!rock"), false, "pl_rock", "Rock", 10)];
    assert!(matches!(
        resolve_routes(&no_fb, Some("!jazz")),
        RouteOutcome::NoPrefixMatch { .. }
    ));
}

#[test]
fn template_renderer_supports_aliases_and_preserves_unknown_placeholders() {
    let ctx = TemplateContext {
        track_title: "Dreams".to_string(),
        artist: "Fleetwood Mac".to_string(),
        playlist_name: "Community Rock".to_string(),
        date: "2026-12-19".to_string(),
        ..TemplateContext::default()
    };

    let rendered = render_template(
        "[{date}] Added {title} ({track_title}) by {artist} -> {playlist} ({playlist_name}) {unknown_var}",
        &ctx,
    );
    assert_eq!(
        rendered,
        "[2026-12-19] Added Dreams (Dreams) by Fleetwood Mac -> Community Rock (Community Rock) {unknown_var}"
    );
}

#[test]
fn discord_button_ids_and_approver_guard() {
    assert_eq!(parse_approval_custom_id("cpm:approve:42"), Some((42, true)));
    assert_eq!(parse_approval_custom_id("cpm:reject:7"), Some((7, false)));
    assert_eq!(parse_approval_custom_id("other:approve:42"), None);
    assert_eq!(parse_approval_custom_id("cpm:approve:abc"), None);

    let approvers = vec!["111111111111111111".to_string(), "222222222222222222".to_string()];
    assert!(is_authorized_approver("111111111111111111", &approvers));
    assert!(!is_authorized_approver("999999999999999999", &approvers));
    assert!(!is_authorized_approver("", &approvers));
}
