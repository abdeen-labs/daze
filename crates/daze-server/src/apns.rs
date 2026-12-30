//! APNs HTTP/2 client using JWT provider authentication.
//!
//! Implements Apple's APNs specification: [sending requests], [handling responses], and
//! [token-based connections].
//!
//! [sending requests]: https://developer.apple.com/documentation/usernotifications/sending-notification-requests-to-apns
//! [handling responses]: https://developer.apple.com/documentation/usernotifications/handling-notification-responses-from-apns
//! [token-based connections]: https://developer.apple.com/documentation/usernotifications/establishing-a-token-based-connection-to-apns

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use daze_proto::PushEnvironment;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER};
use serde::{Deserialize, Serialize};

use crate::clock::Clock;
use crate::push::{OutgoingPush, PushError, PushFuture, PushKind, Pusher, Reason};

const PRODUCTION: &str = "https://api.push.apple.com";
const DEVELOPMENT: &str = "https://api.sandbox.push.apple.com";

/// What the bundle ID of a debug build ends in (`apple/Config/BundleID.xcconfig`). Those are the
/// builds with development tokens.
const DEBUG_SUFFIX: &str = ".debug";

/// APNs rejects tokens older than 1 hour and throttles refreshes more frequent than 20 minutes.
const TOKEN_LIFETIME_SECONDS: i64 = 45 * 60;
const TOKEN_MIN_LIFETIME_SECONDS: i64 = 20 * 60;

/// Well below [`crate::sender::LEASE_SECONDS`] so a delivery lease outlives any HTTP attempt.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct ApnsConfig {
    /// The text of the `.p8` file.
    pub key_pem: String,
    pub key_id: String,
    pub team_id: String,
    /// The app's bundle ID. Debug builds add [`DEBUG_SUFFIX`].
    pub topic: String,
}

impl fmt::Debug for ApnsConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApnsConfig")
            .field("topic", &self.topic)
            .finish_non_exhaustive()
    }
}

/// Where Apple's two servers are. Only tests change it.
#[derive(Debug, Clone)]
pub struct ApnsHosts {
    pub development: String,
    pub production: String,
}

impl Default for ApnsHosts {
    fn default() -> Self {
        Self {
            development: DEVELOPMENT.into(),
            production: PRODUCTION.into(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ApnsSetupError {
    /// Intentionally omits underlying parser details to avoid leaking key material.
    #[error("APNS_KEY is not a valid PEM-encoded ES256 private key")]
    Key,
    #[error("failed to initialize HTTP client: {0}")]
    Client(#[from] reqwest::Error),
}

pub struct ApnsClient {
    http: reqwest::Client,
    hosts: ApnsHosts,
    topic: String,
    key: EncodingKey,
    header: Header,
    team_id: String,
    clock: Arc<dyn Clock>,
    token: Mutex<Option<ProviderToken>>,
}

struct ProviderToken {
    bearer: HeaderValue,
    issued_at: i64,
}

#[derive(Serialize)]
struct Claims<'a> {
    iss: &'a str,
    iat: i64,
}

#[derive(Deserialize, Default)]
struct Failure {
    #[serde(default)]
    reason: String,
    /// Milliseconds.
    timestamp: Option<i64>,
}

impl ApnsClient {
    pub fn new(config: ApnsConfig, clock: Arc<dyn Clock>) -> Result<Self, ApnsSetupError> {
        Self::with_hosts(config, ApnsHosts::default(), clock)
    }

    pub fn with_hosts(
        config: ApnsConfig,
        hosts: ApnsHosts,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, ApnsSetupError> {
        let key =
            EncodingKey::from_ec_pem(config.key_pem.as_bytes()).map_err(|_| ApnsSetupError::Key)?;
        let mut header = Header::new(Algorithm::ES256);
        header.kid = Some(config.key_id);
        let client = Self {
            // APNs requires HTTP/2. Keep-alive pings prevent idle connections from going stale
            // between alerts.
            http: reqwest::Client::builder()
                .http2_prior_knowledge()
                .http2_keep_alive_interval(Duration::from_secs(60))
                .http2_keep_alive_timeout(Duration::from_secs(10))
                .http2_keep_alive_while_idle(true)
                .pool_idle_timeout(None)
                .connect_timeout(CONNECT_TIMEOUT)
                .timeout(REQUEST_TIMEOUT)
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            hosts,
            topic: config.topic,
            key,
            header,
            team_id: config.team_id,
            clock,
            token: Mutex::default(),
        };
        // Validate key usability at startup rather than on the first push.
        client.sign(0).map_err(|_| ApnsSetupError::Key)?;
        Ok(client)
    }

    fn sign(&self, now: i64) -> Result<HeaderValue, Reason> {
        let claims = Claims {
            iss: &self.team_id,
            iat: now,
        };
        let failed = || Reason::new("CannotSignProviderToken");
        let token = jsonwebtoken::encode(&self.header, &claims, &self.key).map_err(|_| failed())?;
        let mut value = HeaderValue::try_from(format!("bearer {token}")).map_err(|_| failed())?;
        value.set_sensitive(true);
        Ok(value)
    }

    fn provider_token(&self) -> Result<HeaderValue, Reason> {
        let now = self.clock.now();
        let mut cached = self.token.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(token) = &*cached
            && (0..TOKEN_LIFETIME_SECONDS).contains(&(now - token.issued_at))
        {
            return Ok(token.bearer.clone());
        }
        let bearer = self.sign(now)?;
        *cached = Some(ProviderToken {
            bearer: bearer.clone(),
            issued_at: now,
        });
        Ok(bearer)
    }

    /// Discards the cached token after an `ExpiredProviderToken` response, provided it is old
    /// enough that APNs will accept a refreshed token (otherwise a clock skew is present).
    fn discard_token(&self) {
        let now = self.clock.now();
        let mut cached = self.token.lock().unwrap_or_else(PoisonError::into_inner);
        cached.take_if(|token| now - token.issued_at >= TOKEN_MIN_LIFETIME_SECONDS);
    }

    async fn send(&self, push: OutgoingPush) -> Result<(), PushError> {
        let (host, topic) = match push.environment {
            PushEnvironment::Development => (
                &self.hosts.development,
                format!("{}{DEBUG_SUFFIX}", self.topic),
            ),
            PushEnvironment::Production => (&self.hosts.production, self.topic.clone()),
        };
        let bearer = self
            .provider_token()
            .map_err(|reason| PushError::Misconfigured { reason })?;
        let mut request = self
            .http
            .post(format!("{host}/3/device/{}", push.token.0))
            .header("authorization", bearer)
            .header("apns-topic", topic)
            .header(
                "apns-push-type",
                match push.kind {
                    PushKind::Alert => "alert",
                    PushKind::Background => "background",
                },
            )
            .header("apns-priority", u16::from(push.priority))
            .header("apns-expiration", push.expiration)
            .header("apns-id", uuid::Uuid::from_bytes(push.apns_id).to_string())
            .body(push.payload);
        if let Some(collapse_id) = push.collapse_id {
            request = request.header("apns-collapse-id", collapse_id);
        }
        // Never log the reqwest error directly because it embeds the request URL (and push token).
        let response = request.send().await.map_err(|error| {
            if error.is_connect() || error.is_builder() {
                PushError::Temporary {
                    reason: Reason::new("CannotConnect"),
                    retry_after: None,
                }
            } else {
                PushError::Unknown {
                    reason: Reason::new(if error.is_timeout() {
                        "TimedOut"
                    } else {
                        "ConnectionLost"
                    }),
                }
            }
        })?;
        let status = response.status().as_u16();
        if status == 200 {
            return Ok(());
        }
        let retry_after = retry_after(response.headers());
        // Even if reading or parsing the body fails, the non-200 status confirms rejection.
        let failure = match response.bytes().await {
            Ok(body) => serde_json::from_slice(&body).unwrap_or_default(),
            Err(_) => Failure::default(),
        };
        let error = classify(status, &failure, retry_after);
        if failure.reason == "ExpiredProviderToken" {
            self.discard_token();
        }
        Err(error)
    }
}

fn retry_after(headers: &HeaderMap) -> Option<u32> {
    headers.get(RETRY_AFTER)?.to_str().ok()?.parse().ok()
}

fn classify(status: u16, failure: &Failure, retry_after: Option<u32>) -> PushError {
    let reason = if failure.reason.is_empty() {
        Reason::new("NoReasonGiven")
    } else {
        Reason::new(&failure.reason)
    };
    match (status, failure.reason.as_str()) {
        (410, _) => PushError::Unregistered {
            since: failure.timestamp.map(|millis| millis.div_euclid(1000)),
        },
        (400, "BadDeviceToken") => PushError::BadToken,
        (403, "ExpiredProviderToken") | (429 | 500..=599, _) | (400, "IdleTimeout") => {
            PushError::Temporary {
                reason,
                retry_after,
            }
        }
        // `Forbidden` is on Apple's list of what not to retry; the rest is about our key.
        (403, reason_text) if reason_text != "Forbidden" => PushError::Misconfigured { reason },
        _ => PushError::Rejected { reason },
    }
}

impl Pusher for ApnsClient {
    fn push(&self, push: OutgoingPush) -> PushFuture<'_> {
        Box::pin(self.send(push))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classified(status: u16, reason: &str) -> PushError {
        let failure = Failure {
            reason: reason.into(),
            timestamp: Some(1_700_000_000_999),
        };
        classify(status, &failure, Some(7))
    }

    #[test]
    fn every_documented_response_is_handled_as_apple_asks() {
        for reason in ["Unregistered", "ExpiredToken"] {
            assert_eq!(
                classified(410, reason),
                PushError::Unregistered {
                    since: Some(1_700_000_000)
                }
            );
        }
        assert_eq!(classified(400, "BadDeviceToken"), PushError::BadToken);
        for (status, reason) in [
            (429, "TooManyRequests"),
            (429, "TooManyProviderTokenUpdates"),
            (500, "InternalServerError"),
            (503, "ServiceUnavailable"),
            (503, "Shutdown"),
            (403, "ExpiredProviderToken"),
        ] {
            assert_eq!(
                classified(status, reason),
                PushError::Temporary {
                    reason: Reason::new(reason),
                    retry_after: Some(7)
                }
            );
        }
        for reason in [
            "InvalidProviderToken",
            "MissingProviderToken",
            "BadEnvironmentKeyIdInToken",
            "UnrelatedKeyIdInToken",
        ] {
            assert_eq!(
                classified(403, reason),
                PushError::Misconfigured {
                    reason: Reason::new(reason)
                }
            );
        }
        for (status, reason) in [
            (400, "DeviceTokenNotForTopic"),
            (400, "BadTopic"),
            (403, "Forbidden"),
            (404, "BadPath"),
            (413, "PayloadTooLarge"),
        ] {
            assert_eq!(
                classified(status, reason),
                PushError::Rejected {
                    reason: Reason::new(reason)
                }
            );
        }
    }

    #[test]
    fn a_reason_can_hold_no_token_or_address() {
        assert_eq!(Reason::new("a1b2 me@x.org").to_string(), "abmexorg");
        assert_eq!(Reason::new(&"x".repeat(100)).to_string().len(), 64);
    }
}
