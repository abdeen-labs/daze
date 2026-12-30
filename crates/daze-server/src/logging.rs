//! Logging privacy policy and filter configuration.
//!
//! Never log: request or response bodies, headers, raw request paths (only matched route
//! templates), account or calendar IDs, push tokens, client IPs, invite codes, or any Google
//! webhook data beyond whether the channel was recognized. Device IDs are truncated to 8 hex
//! characters, enough to correlate a single device without exposing full IDs.
//!
//! Dependency errors are logged only where formatting cannot leak user data (see
//! `error::ApiError` for Postgres and `apns` for HTTP client errors).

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

/// Builds an [`EnvFilter`] from a `RUST_LOG`-style level string while keeping third-party
/// crates at `warn` so increasing log verbosity cannot leak headers, URLs, or SQL parameters.
pub fn filter(directives: &str) -> EnvFilter {
    // Parse only a global level; per-target directives would override `QUIET` below.
    let level = Some(directives)
        // An empty string would otherwise parse as `error`.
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
