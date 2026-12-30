//! Google Calendar HTTP client and error mapping.
//!
//! Request URLs contain calendar IDs (often email addresses) and requests carry OAuth tokens.
//! Errors are mapped to fixed user-facing sentences so neither Google's raw error messages
//! (which may echo request data) nor reqwest errors (which include URLs) leak sensitive data.

use std::sync::LazyLock;
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue, IF_MATCH, RETRY_AFTER};
use reqwest::{Client, Method, Url, redirect};
use serde_json::Value;

use crate::error::Error;

/// Google OAuth and Calendar API endpoints. Tests override these with a local server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    /// OAuth authorization endpoint opened in the browser.
    pub authorize: String,
    pub token: String,
    pub revoke: String,
    /// Calendar API base URL including version.
    pub api: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            authorize: "https://accounts.google.com/o/oauth2/v2/auth".to_string(),
            token: "https://oauth2.googleapis.com/token".to_string(),
            revoke: "https://oauth2.googleapis.com/revoke".to_string(),
            api: "https://www.googleapis.com/calendar/v3".to_string(),
        }
    }
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(60);
/// One page of 2,500 events with long descriptions stays well below this.
const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;

/// Fixed user-facing error messages for failed Google requests.
pub mod failure {
    pub const OFFLINE: &str = "Couldn't reach Google.";
    pub const TIMED_OUT: &str = "Google timed out.";
    pub const BUSY: &str = "Google is rate-limiting requests. Retrying later.";
    pub const SERVER_PROBLEM: &str = "Google Calendar is having issues. Retrying later.";
    pub const SIGN_IN: &str = "Sign in to this Google account again.";
    pub const CHANGED: &str = "Modified elsewhere at the same time. Try again.";
    pub const MISSING: &str = "This no longer exists on Google.";
    pub const REFUSED: &str = "Google didn't allow this change.";
    pub const INVALID: &str = "Google rejected this change.";
    pub const DUPLICATE: &str = "This already exists on Google.";
    pub const UNEXPECTED: &str = "Unexpected response from Google.";
    pub const CLIENT: &str = "Google rejected this version of Daze.";
    pub const NOT_SAVED: &str = "Couldn't save changes from Google.";
    pub const KEYCHAIN: &str = "Couldn't read the Google login from the Keychain.";

    pub const ALL: [&str; 14] = [
        OFFLINE,
        TIMED_OUT,
        BUSY,
        SERVER_PROBLEM,
        SIGN_IN,
        CHANGED,
        MISSING,
        REFUSED,
        INVALID,
        DUPLICATE,
        UNEXPECTED,
        CLIENT,
        NOT_SAVED,
        KEYCHAIN,
    ];
}

/// Categorized Google API request failures.
#[derive(Debug)]
pub enum ApiError {
    /// No response received; the request may still have reached Google.
    Offline(&'static str),
    /// Rate-limited. Includes the `Retry-After` duration if provided.
    Busy(Option<Duration>),
    /// Transient server error on Google's side.
    Server,
    /// Credentials are invalid or revoked; user must sign in again.
    SignIn,
    /// Resource ETag no longer matches `If-Match`.
    Changed,
    /// Resource not found or deleted.
    Missing,
    /// Sync token expired; a full sync is required.
    FullSyncRequired,
    /// Resource ID already exists.
    Duplicate,
    Refused,
    Invalid,
    /// OAuth client ID was rejected.
    Client,
    Unexpected,
    /// Local database, secret store, or request construction failure.
    Local(Error),
}

impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        ApiError::Local(error)
    }
}

impl ApiError {
    /// Returns true if the request can be retried automatically.
    pub fn is_temporary(&self) -> bool {
        matches!(
            self,
            Self::Offline(_) | Self::Busy(_) | Self::Server | Self::Unexpected
        )
    }

    pub fn sentence(&self) -> &'static str {
        match self {
            Self::Offline(sentence) => sentence,
            Self::Busy(_) => failure::BUSY,
            Self::Server => failure::SERVER_PROBLEM,
            Self::SignIn => failure::SIGN_IN,
            Self::Changed => failure::CHANGED,
            Self::Missing => failure::MISSING,
            Self::Duplicate => failure::DUPLICATE,
            Self::Refused => failure::REFUSED,
            Self::Invalid => failure::INVALID,
            Self::Client => failure::CLIENT,
            Self::FullSyncRequired | Self::Unexpected => failure::UNEXPECTED,
            Self::Local(Error::Other(_)) => failure::KEYCHAIN,
            Self::Local(_) => failure::NOT_SAVED,
        }
    }
}

impl From<ApiError> for Error {
    fn from(error: ApiError) -> Self {
        let sentence = error.sentence().to_string();
        match error {
            ApiError::Local(error) => error,
            ApiError::Missing => Error::NotFound(sentence),
            ApiError::Refused => Error::ReadOnly(sentence),
            ApiError::Invalid | ApiError::Duplicate => Error::InvalidData(sentence),
            _ => Error::Network(sentence),
        }
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

pub enum Body<'a> {
    None,
    Json(&'a Value),
    Form(&'a [(&'a str, &'a str)]),
}

/// Parsed HTTP response from Google.
pub struct Answer {
    pub status: u16,
    pub json: Value,
    retry_after: Option<Duration>,
}

impl Answer {
    /// Extracts the Calendar API error reason.
    /// https://developers.google.com/workspace/calendar/api/guides/errors
    fn reason(&self) -> &str {
        self.json["error"]["errors"][0]["reason"]
            .as_str()
            .unwrap_or_default()
    }

    pub fn into_result(self) -> ApiResult<Value> {
        let error = match (self.status, self.reason()) {
            (200..=299, _) => return Ok(self.json),
            (401, _) => ApiError::SignIn,
            // Rate limits are reported as either 403 or 429.
            (
                403,
                "rateLimitExceeded" | "userRateLimitExceeded" | "quotaExceeded" | "usageLimits",
            )
            | (429, _) => ApiError::Busy(self.retry_after),
            (403, _) => ApiError::Refused,
            (404, _) => ApiError::Missing,
            (410, "fullSyncRequired" | "updatedMinTooLongAgo") => ApiError::FullSyncRequired,
            (410, _) => ApiError::Missing,
            // Transient concurrent-write conflict, distinct from a duplicate ID.
            (409, "conflict") => ApiError::Server,
            (409, _) => ApiError::Duplicate,
            (412, _) => ApiError::Changed,
            (400..=499, _) => ApiError::Invalid,
            (500..=599, _) => ApiError::Server,
            _ => ApiError::Unexpected,
        };
        Err(error)
    }
}

type BuildClient = Box<dyn FnOnce() -> Option<Client> + Send>;

pub struct Http {
    /// Lazily initialized so TLS/client setup errors do not block app startup.
    client: LazyLock<Option<Client>, BuildClient>,
    pub endpoints: Endpoints,
}

impl Http {
    pub fn new(endpoints: Endpoints) -> Self {
        let addresses = [&endpoints.token, &endpoints.revoke, &endpoints.api];
        // Allow plain HTTP only for local test servers on 127.0.0.1.
        let https_only = !addresses
            .iter()
            .all(|address| address.starts_with("http://127.0.0.1:"));
        Self {
            client: LazyLock::new(Box::new(move || {
                let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
                let builder = Client::builder()
                    .user_agent(concat!("Daze/", env!("CARGO_PKG_VERSION")))
                    .connect_timeout(CONNECT_TIMEOUT)
                    .timeout(TOTAL_TIMEOUT)
                    // Google APIs do not redirect; never forward bearer tokens across redirects.
                    .redirect(redirect::Policy::none())
                    .referer(false)
                    .gzip(true)
                    .https_only(https_only);
                let builder = if https_only {
                    builder
                } else {
                    builder.no_proxy()
                };
                builder.build().ok()
            })),
            endpoints,
        }
    }

    pub async fn send(
        &self,
        method: Method,
        url: Url,
        bearer: Option<&str>,
        etag: Option<&str>,
        body: Body<'_>,
    ) -> ApiResult<Answer> {
        let client = self
            .client
            .as_ref()
            .ok_or(ApiError::Offline(failure::OFFLINE))?;
        let mut request = client.request(method, url);
        if let Some(token) = bearer {
            let mut value =
                HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| ApiError::SignIn)?;
            // Exclude the token from reqwest debug output.
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
        if let Some(etag) = etag.and_then(|etag| HeaderValue::from_str(etag).ok()) {
            request = request.header(IF_MATCH, etag);
        }
        request = match body {
            // Explicitly send an empty body so POST sets Content-Length: 0.
            Body::None => request.body(Vec::new()),
            Body::Json(json) => request
                .header(CONTENT_TYPE, "application/json")
                .body(json.to_string()),
            Body::Form(pairs) => request
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(
                    url::form_urlencoded::Serializer::new(String::new())
                        .extend_pairs(pairs)
                        .finish(),
                ),
        };
        let mut response = request.send().await.map_err(|e| no_answer(&e))?;
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok()?.parse().ok())
            .map(Duration::from_secs);
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| no_answer(&e))? {
            if bytes.len() + chunk.len() > MAX_BODY_BYTES {
                return Err(ApiError::Unexpected);
            }
            bytes.extend_from_slice(&chunk);
        }
        let json = match serde_json::from_slice(&bytes) {
            Ok(json) => json,
            // DELETE returns an empty body, and proxy errors may return HTML.
            Err(_) if bytes.is_empty() || status >= 300 => Value::Null,
            Err(_) => return Err(ApiError::Unexpected),
        };
        Ok(Answer {
            status,
            json,
            retry_after,
        })
    }
}

fn no_answer(error: &reqwest::Error) -> ApiError {
    ApiError::Offline(if error.is_timeout() {
        failure::TIMED_OUT
    } else {
        failure::OFFLINE
    })
}
