//! Requests to Google, and what their answers mean.
//!
//! Request addresses contain calendar IDs, which are often email addresses, and requests
//! carry tokens. So an error here is only ever one of a few kinds with a fixed sentence:
//! never Google's own message, which can quote what was sent, nor the HTTP library's, which
//! names the address.

use std::sync::LazyLock;
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue, IF_MATCH, RETRY_AFTER};
use reqwest::{Client, Method, Url, redirect};
use serde_json::Value;

use crate::error::Error;

/// Where Google's servers are. Tests put a server of their own here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    /// The page the user signs in on.
    pub authorize: String,
    pub token: String,
    pub revoke: String,
    /// The Calendar API, up to its version.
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

/// Everything that is ever said about a request that failed. The app shows these as they are.
pub mod failure {
    pub const OFFLINE: &str = "Google couldn't be reached.";
    pub const TIMED_OUT: &str = "Google took too long to answer.";
    pub const BUSY: &str = "Google is getting too many requests. Daze will try again later.";
    pub const SERVER_PROBLEM: &str = "Google is having problems. Daze will try again later.";
    pub const SIGN_IN: &str = "Sign in to this Google account again.";
    pub const CHANGED: &str = "This was changed somewhere else at the same time. Try again.";
    pub const MISSING: &str = "This no longer exists on Google.";
    pub const REFUSED: &str = "Google didn't allow this change.";
    pub const INVALID: &str = "Google couldn't use this change.";
    pub const DUPLICATE: &str = "Google already has this.";
    pub const UNEXPECTED: &str = "Google gave an unexpected answer.";
    pub const CLIENT: &str = "Google doesn't accept this version of Daze.";
    pub const NOT_SAVED: &str = "The changes from Google couldn't be saved.";
    pub const KEYCHAIN: &str = "The Google login couldn't be read from the Keychain.";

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

/// Why a request didn't work, by what to do about it.
#[derive(Debug)]
pub enum ApiError {
    /// No answer. The request may have arrived all the same.
    Offline(&'static str),
    /// Too many requests. Google may say how long to wait.
    Busy(Option<Duration>),
    /// A passing problem on Google's side.
    Server,
    /// The login is no longer good.
    SignIn,
    /// The resource is no longer the version named in `If-Match`.
    Changed,
    /// It isn't there, or was deleted.
    Missing,
    /// The sync token is too old, and everything has to be read again.
    FullSyncRequired,
    /// The ID chosen for a new resource is taken.
    Duplicate,
    Refused,
    Invalid,
    /// The client ID isn't accepted.
    Client,
    Unexpected,
    /// The database or the secret store failed, or the request made no sense.
    Local(Error),
}

impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        ApiError::Local(error)
    }
}

impl ApiError {
    /// Worth trying again without anyone doing anything.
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

/// Google's answer, whatever its status.
pub struct Answer {
    pub status: u16,
    pub json: Value,
    retry_after: Option<Duration>,
}

impl Answer {
    /// The reason in the shape every Calendar API error has.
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
            // The same limits are reported with either status.
            (
                403,
                "rateLimitExceeded" | "userRateLimitExceeded" | "quotaExceeded" | "usageLimits",
            )
            | (429, _) => ApiError::Busy(self.retry_after),
            (403, _) => ApiError::Refused,
            (404, _) => ApiError::Missing,
            (410, "fullSyncRequired" | "updatedMinTooLongAgo") => ApiError::FullSyncRequired,
            (410, _) => ApiError::Missing,
            // Not about an ID that exists, but about two writes at once.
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
    /// Built on first use, so that a problem with it can't keep the app from opening.
    client: LazyLock<Option<Client>, BuildClient>,
    pub endpoints: Endpoints,
}

impl Http {
    pub fn new(endpoints: Endpoints) -> Self {
        let addresses = [&endpoints.token, &endpoints.revoke, &endpoints.api];
        // Only a test's own server is asked without encryption.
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
                    // The API doesn't redirect, and a token must not follow one elsewhere.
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
            // Keeps it out of the library's own debug output.
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
        if let Some(etag) = etag.and_then(|etag| HeaderValue::from_str(etag).ok()) {
            request = request.header(IF_MATCH, etag);
        }
        request = match body {
            // A POST without a body still has to say so.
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
            // Deleting answers with nothing, and errors can come from a proxy in HTML.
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
