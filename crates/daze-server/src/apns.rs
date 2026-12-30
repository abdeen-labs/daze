//! Apple's push service, over HTTP/2 and with a provider token.
//!
//! Written from Apple's documentation: [sending requests], [handling responses] and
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

/// Apple refuses a token over an hour old and wants no new one within 20 minutes.
const TOKEN_LIFETIME_SECONDS: i64 = 45 * 60;
const TOKEN_MIN_LIFETIME_SECONDS: i64 = 20 * 60;

/// Far below [`crate::sender::LEASE_SECONDS`], so that a delivery's lease outlives any request.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct ApnsConfig {
    /// The text of the `.p8` file.
    pub key_pem: String,
    pub key_id: String,
    pub team_id: String,
    /// The app's bundle ID.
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
    /// Says nothing else, since the key is a secret.
    #[error("APNS_KEY is not an ES256 private key in PEM form")]
    Key,
    #[error("the HTTP client could not be set up: {0}")]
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
            // Apple speaks nothing but HTTP/2. Pings keep a connection that is idle between
            // alerts from being found dead when the next one is due.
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
        // Finds out about a key of the wrong kind now and not when the first alert is due.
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

    /// Called when Apple finds the token too old. If it is newer than Apple allows a new one
    /// to be, a clock is wrong and another token wouldn't help.
    fn discard_token(&self) {
        let now = self.clock.now();
        let mut cached = self.token.lock().unwrap_or_else(PoisonError::into_inner);
        cached.take_if(|token| now - token.issued_at >= TOKEN_MIN_LIFETIME_SECONDS);
    }

    async fn send(&self, push: OutgoingPush) -> Result<(), PushError> {
        let host = match push.environment {
            PushEnvironment::Development => &self.hosts.development,
            PushEnvironment::Production => &self.hosts.production,
        };
        let bearer = self
            .provider_token()
            .map_err(|reason| PushError::Misconfigured { reason })?;
        let mut request = self
            .http
            .post(format!("{host}/3/device/{}", push.token.0))
            .header("authorization", bearer)
            .header("apns-topic", &self.topic)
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
        // The error itself is never logged: it contains the URL, and that the push token.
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
        // Whatever the body says, the status already tells that the push wasn't accepted.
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
