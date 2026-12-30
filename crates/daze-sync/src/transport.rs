//! Authenticated HTTPS request signing and retry transport.
//!
//! Each retry is re-signed with a fresh nonce and timestamp. Request bodies stay identical
//! across retries except for recovery login, which embeds a second signature over the nonce.
//!
//! # Idempotency under dropped responses
//!
//! A timed-out or broken connection (*uncertain* failure) may still have committed server-side,
//! so every retried endpoint relies on idempotency:
//!
//! | Request | Retry behavior |
//! | --- | --- |
//! | `GET` | read-only |
//! | Create account | idempotent for the same account and device |
//! | Delete account | device is unknown afterward; `BadSignature` while uncertain counts as done |
//! | Delete device, push token, dismissals, `PUT` channel | idempotent server response |
//! | Open pairing | `AlreadyExists` while uncertain (random session ID proves ownership) |
//! | Claim, approve, put records | server deduplicates identical ciphertext bytes |
//! | Replace recovery key | client observes its own entry in the updated roster |
//! | Recovery login | idempotent for the same device |
//! | Publish alerts | `StaleRevision`; client refetches and diffs decrypted set |
//! | Start rotation | replaces this device's prior open rotation |
//! | Stage records/alerts | overwrites |
//! | Commit rotation | `NotFound`; client checks generation and matches its committed roster pin |
//! | Cancel pairing/rotation, delete channel | `NotFound` counts as done |
//!
//! Record writes also embed per-device write counters inside the encrypted envelope to detect
//! lost-response writes even after concurrent peer writes; see [`crate::records`].

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use daze_crypto::{DeviceKeys, RequestToSign};
use daze_proto::{Bytes, ErrorBody, ErrorCode, ErrorResponse, RotationId, headers};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::runtime::{BoxFuture, Runtime};
use crate::{Error, Result};

const ATTEMPTS: u32 = 4;
const FIRST_WAIT: Duration = Duration::from_millis(500);
/// Cap on per-retry backoff; longer delays fail fast and let the caller reschedule.
const LONGEST_WAIT: Duration = Duration::from_secs(8);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Exceeds the server's 60-second request timeout so the server times out first.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(75);
/// Hard cap on response body size (>2x max protocol page) against untrusted servers.
const MAX_ANSWER_BYTES: usize = 24 * 1024 * 1024;

/// Canonical sync server hostname (`host` or `host:port`, lowercase, non-default port only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerAddress {
    host: String,
    is_loopback: bool,
}

impl ServerAddress {
    /// Parses `host` or `host:port` (no scheme or path). Loopback addresses use HTTP for
    /// local development; all other hosts require HTTPS. Fails with [`Error::InvalidAddress`].
    pub fn new(host: &str) -> Result<Self> {
        let host = host.to_ascii_lowercase();
        let invalid = || Error::InvalidAddress;
        let url = reqwest::Url::parse(&format!("https://{host}/")).map_err(|_| invalid())?;
        let name = url.host_str().ok_or_else(invalid)?;
        let port = url
            .port()
            .map(|port| format!(":{port}"))
            .unwrap_or_default();
        if format!("{name}{port}") != host {
            return Err(invalid());
        }
        let is_loopback = matches!(name, "localhost" | "127.0.0.1" | "[::1]");
        Ok(Self { host, is_loopback })
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    fn url(&self, path: &str) -> String {
        let scheme = if self.is_loopback { "http" } else { "https" };
        format!("{scheme}://{}{path}", self.host)
    }
}

pub struct WireRequest {
    pub method: &'static str,
    /// With the query, exactly as signed.
    pub path: String,
    pub headers: [(&'static str, String); 4],
    pub body: Vec<u8>,
}

pub struct WireAnswer {
    pub status: u16,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireError {
    /// Failed before transmission; server definitely did not receive the request.
    NotSent,
    /// Connection dropped or timed out; server may have processed the request.
    Lost,
}

/// Single-attempt HTTP transport abstraction (production [`HttpWire`] or test fault injector).
pub trait Wire: Send + Sync {
    fn send(&self, request: WireRequest) -> BoxFuture<'_, Result<WireAnswer, WireError>>;
}

pub struct HttpWire {
    address: ServerAddress,
    client: reqwest::Client,
}

impl HttpWire {
    pub fn new(address: ServerAddress) -> Result<Self> {
        // Process-wide and settable once; ignoring AlreadySet from another caller is expected.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let client = reqwest::Client::builder()
            .user_agent(concat!("Daze/", env!("CARGO_PKG_VERSION")))
            .https_only(!address.is_loopback)
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(TOTAL_TIMEOUT)
            // Signatures bind exact host and path, so redirects must never be followed.
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .build()
            .map_err(|_| Error::Offline)?;
        Ok(Self { address, client })
    }

    async fn exchange(&self, request: WireRequest) -> Result<WireAnswer, WireError> {
        let method = reqwest::Method::from_bytes(request.method.as_bytes())
            .map_err(|_| WireError::NotSent)?;
        let url = self.address.url(&request.path);
        let mut builder = self.client.request(method, url);
        for (name, value) in request.headers {
            builder = builder.header(name, value);
        }
        if !request.body.is_empty() {
            builder = builder
                .header("content-type", "application/json")
                .body(request.body);
        }
        // Discard reqwest error details because they embed request URLs containing IDs.
        let mut response = builder.send().await.map_err(|error| {
            if error.is_connect() || error.is_builder() {
                WireError::NotSent
            } else {
                WireError::Lost
            }
        })?;
        let status = response.status().as_u16();
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| WireError::Lost)? {
            if body.len() + chunk.len() > MAX_ANSWER_BYTES {
                return Err(WireError::Lost);
            }
            body.extend_from_slice(&chunk);
        }
        Ok(WireAnswer { status, body })
    }
}

impl Wire for HttpWire {
    fn send(&self, request: WireRequest) -> BoxFuture<'_, Result<WireAnswer, WireError>> {
        Box::pin(self.exchange(request))
    }
}

/// Request failure paired with server error code and whether execution is uncertain.
#[derive(Debug)]
pub(crate) struct Failure {
    pub error: Error,
    pub code: Option<ErrorCode>,
    pub uncertain: bool,
}

impl Failure {
    pub fn is(&self, code: ErrorCode) -> bool {
        self.code == Some(code)
    }
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Self {
        failure.error
    }
}

pub(crate) type Call<T> = std::result::Result<T, Failure>;

/// Constructs the request body given the request metadata to sign.
type MakeBody<'a> = &'a (dyn Fn(&RequestToSign<'_>) -> Vec<u8> + Send + Sync);

/// Request signer and retry driver.
pub(crate) struct Transport {
    host: String,
    wire: Arc<dyn Wire>,
    runtime: Runtime,
    /// Server-minus-local clock offset learned from `ClockSkew` responses. Used strictly for
    /// request signing so an untrusted server cannot skew local expiration checks.
    skew: AtomicI64,
}

impl Transport {
    pub fn new(address: &ServerAddress, wire: Arc<dyn Wire>, runtime: Runtime) -> Self {
        Self {
            host: address.host().to_owned(),
            wire,
            runtime,
            skew: AtomicI64::new(0),
        }
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub async fn get<T: DeserializeOwned>(&self, keys: &DeviceKeys, path: &str) -> Call<T> {
        let body = self.send(keys, "GET", path, &|_| Vec::new()).await?;
        parse(&body)
    }

    pub async fn delete(&self, keys: &DeviceKeys, path: &str) -> Call<()> {
        self.send(keys, "DELETE", path, &|_| Vec::new()).await?;
        Ok(())
    }

    /// Deletes a resource, treating `NotFound` as already deleted.
    pub async fn delete_if_there(&self, keys: &DeviceKeys, path: &str) -> Call<()> {
        match self.delete(keys, path).await {
            Err(failure) if failure.is(ErrorCode::NotFound) => Ok(()),
            done => done,
        }
    }

    /// Sends a JSON request expecting an empty response body.
    pub async fn tell(
        &self,
        keys: &DeviceKeys,
        method: &'static str,
        path: &str,
        body: &(impl Serialize + Sync),
    ) -> Call<()> {
        let body = to_json(body)?;
        self.send(keys, method, path, &|_| body.clone()).await?;
        Ok(())
    }

    pub async fn ask<T: DeserializeOwned>(
        &self,
        keys: &DeviceKeys,
        path: &str,
        body: &(impl Serialize + Sync),
    ) -> Call<T> {
        let body = to_json(body)?;
        let answer = self.send(keys, "POST", path, &|_| body.clone()).await?;
        parse(&answer)
    }

    pub async fn send(
        &self,
        keys: &DeviceKeys,
        method: &'static str,
        path: &str,
        body: MakeBody<'_>,
    ) -> Call<Vec<u8>> {
        let mut uncertain = false;
        let mut clock_was_set = false;
        let mut attempt = 0;
        loop {
            attempt += 1;
            let request = self.sign(keys, method, path, body);
            let (error, code, wait) = match self.wire.send(request).await {
                Ok(answer) if (200..300).contains(&answer.status) => return Ok(answer.body),
                Err(lost) => {
                    uncertain |= lost == WireError::Lost;
                    (Error::Offline, None, None)
                }
                Ok(answer) => {
                    let error = parse_error(&answer);
                    if error.code == ErrorCode::ClockSkew
                        && !clock_was_set
                        && let Some(theirs) = error.server_time
                    {
                        let skew = theirs.saturating_sub(self.runtime.now());
                        self.skew.store(skew, Ordering::Relaxed);
                        clock_was_set = true;
                        continue;
                    }
                    if error.code == ErrorCode::Replayed && attempt < ATTEMPTS {
                        // A network intermediary duplicated the request; the first copy already succeeded.
                        uncertain = true;
                        continue;
                    }
                    let failure = Error::from_server(&error);
                    if !matches!(failure, Error::Busy { .. }) {
                        return Err(Failure {
                            error: failure,
                            code: Some(error.code),
                            uncertain,
                        });
                    }
                    // Server 5xx/timeout may have committed before failing; 429 did not.
                    uncertain |= error.code != ErrorCode::RateLimited;
                    let wait = error.retry_after.map(|s| Duration::from_secs(s.into()));
                    (failure, Some(error.code), wait)
                }
            };
            log::info!("{method} attempt {attempt} failed: {error}");
            if attempt >= ATTEMPTS || wait.is_some_and(|wait| wait > LONGEST_WAIT) {
                return Err(Failure {
                    error,
                    code,
                    uncertain,
                });
            }
            let wait = self.backoff(attempt).max(wait.unwrap_or_default());
            (self.runtime.pause)(wait).await;
        }
    }

    /// Exponential backoff with equal jitter (50%–100%) to desynchronize retrying clients.
    fn backoff(&self, attempt: u32) -> Duration {
        let longest = (FIRST_WAIT * 2u32.pow(attempt - 1)).min(LONGEST_WAIT);
        let share = u64::from(u32::from_le_bytes(self.runtime.random_bytes()));
        let half = longest.as_millis() as u64 / 2;
        Duration::from_millis(half + half * share / u64::from(u32::MAX))
    }

    fn sign(
        &self,
        keys: &DeviceKeys,
        method: &'static str,
        path: &str,
        body: MakeBody<'_>,
    ) -> WireRequest {
        let skew = self.skew.load(Ordering::Relaxed);
        let mut request = RequestToSign {
            host: &self.host,
            method,
            path_and_query: path,
            device_id: keys.id(),
            timestamp: self.runtime.now().saturating_add(skew),
            nonce: self.runtime.random_bytes(),
            body: &[],
        };
        let body = body(&request);
        request.body = &body;
        let signature = request.sign(keys);
        let headers = [
            (headers::DEVICE, keys.id().to_string()),
            (headers::TIMESTAMP, request.timestamp.to_string()),
            (headers::NONCE, RotationId(request.nonce).to_string()),
            (headers::SIGNATURE, base64_text(signature)),
        ];
        WireRequest {
            method,
            path: path.to_owned(),
            headers,
            body,
        }
    }
}

fn base64_text(signature: [u8; 64]) -> String {
    match serde_json::to_value(Bytes(signature)) {
        Ok(serde_json::Value::String(text)) => text,
        _ => unreachable!("bytes are written as a string"),
    }
}

pub(crate) fn to_json(body: &impl Serialize) -> Call<Vec<u8>> {
    serde_json::to_vec(body).map_err(|_| Failure {
        error: Error::Damaged,
        code: None,
        uncertain: false,
    })
}

/// Parses a JSON response body, flagging parse errors as uncertain since the server ran the request.
pub(crate) fn parse<T: DeserializeOwned>(body: &[u8]) -> Call<T> {
    serde_json::from_slice(body).map_err(|_| Failure {
        error: Error::UnexpectedAnswer,
        code: None,
        uncertain: true,
    })
}

/// Parses a structured server error, falling back to HTTP status codes for proxy/gateway errors.
fn parse_error(answer: &WireAnswer) -> ErrorBody {
    match serde_json::from_slice::<ErrorResponse>(&answer.body) {
        Ok(response) if response.error.code != ErrorCode::Unknown => response.error,
        _ => {
            let code = match answer.status {
                429 => ErrorCode::RateLimited,
                500.. => ErrorCode::Unavailable,
                _ => ErrorCode::Unknown,
            };
            ErrorResponse::new(code, "").error
        }
    }
}
