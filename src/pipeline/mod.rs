pub mod dedup;
pub mod parser;
pub mod processor;
pub mod router;
pub mod shortlink;

pub use dedup::{check_duplicate, jaro_winkler, normalize_title_artist, DuplicateMatch};
pub use parser::{parse_message, ParsedMessage, ParsedTrack, MAX_LINKS_PER_MESSAGE};
pub use processor::{
    ApprovalOutcome, CatchupBatchReport, DiscordMessenger, MessageProcessReport, PipelineProcessor,
    SpotifyService, SubmissionInput,
};
pub use router::{resolve_routes, RouteOutcome, RouteTarget};
pub use shortlink::{
    build_shortlink_client, extract_canonical_track_url, extract_short_links, resolve_short_link,
    resolve_short_link_with_allowlist, ShortLinkError, ALLOWED_SHORTLINK_HOST, MAX_REDIRECT_HOPS,
    SHORTLINK_TIMEOUT,
};
