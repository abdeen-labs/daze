//! What may be logged.
//!
//! Never: request or response bodies, headers, the paths of requests (only the pattern a path
//! matched), account or calendar IDs, push tokens, client addresses, invite codes, and anything
//! from Google's requests but whether the notice was for a known channel. Device IDs are cut to
//! eight characters, enough to tell a user's devices apart.
//!
//! Errors of libraries are logged only where their text can't quote data: see
//! `error::ApiError` for Postgres and `apns` for the HTTP client.

use std::fmt;

use daze_proto::DeviceId;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::EnvFilter;

/// Libraries that would log headers, URLs or queries at their lower levels.
const QUIET: [&str; 8] = [
    "axum=warn",
    "h2=warn",
    "hyper=warn",
    "hyper_util=warn",
    "reqwest=warn",
    "rustls=warn",
    "sqlx=warn",
    "tower=warn",
];

/// The filter for `directives`, such as the value of `RUST_LOG`. Whatever they ask for, the
/// libraries stay quiet, so that turning up the log to look for a problem reveals nothing.
pub fn filter(directives: &str) -> EnvFilter {
    // Of these only a level is taken. More specific directives would beat the ones below.
    let level = Some(directives)
        // Which would parse, as `error`.
        .filter(|directives| !directives.is_empty())
        .and_then(|directives| directives.parse().ok())
        .unwrap_or(LevelFilter::INFO);
    QUIET
        .iter()
        .fold(EnvFilter::new(level.to_string()), |filter, directive| {
            filter.add_directive(directive.parse().expect("the directives above are valid"))
        })
}

/// Enough of a device ID to follow one device through the log.
pub(crate) struct ShortId(pub DeviceId);

impl fmt::Display for ShortId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.0[..4]
            .iter()
            .try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}
