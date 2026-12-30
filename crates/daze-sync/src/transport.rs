//! Signed requests over HTTPS, tried again when that is safe.
//!
//! Every attempt is signed anew, with its own nonce and time. The body stays the same bytes,
//! except for a recovery login, whose body contains a second signature over the nonce.
//!
//! # What happens when an answer is lost
//!
//! An attempt that broke off may still have been carried out, so repeating one must do no harm.
//! *Uncertain* below means that an earlier attempt may have been carried out.
//!
//! | Request | Repeating it |
//! | --- | --- |
//! | every `GET` | changes nothing |
//! | create the account | succeeds for the same account and device |
//! | delete the account | the device is unknown afterward: `bad_signature` while uncertain counts as done |
//! | remove a device, its push token, dismissals, `PUT` a channel | the server answers the same again |
//! | open a pairing | `already_exists` while uncertain: the ID is random, so the session is this device's own |
//! | claim, approve, records | the server recognizes the same bytes |
//! | replace the recovery key | if the roster moved on since, the client finds its own entry in it |
//! | recovery login | succeeds for the same device |
//! | publish alerts | `stale_revision`; the client fetches the set and finds its own upload in it |
//! | start a rotation | replaces the one this device had open |
//! | stage records or alerts | overwrites |
//! | commit a rotation | `not_found`; the client asks for the generation and looks for its own roster |
//! | cancel a pairing or rotation, delete a channel | `not_found` counts as done |
//!
//! A record write also carries a number of its own in the encrypted content, so that a device
//! finds out whether its write was carried out even after others wrote on top; see
//! [`crate::records`].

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
/// A call doesn't wait longer than this between attempts; it fails and leaves it to the caller.
const LONGEST_WAIT: Duration = Duration::from_secs(8);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Longer than the server's own limit of 60 seconds, so that it is the one to give up.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(75);
/// Over twice the largest page the contract allows. The server isn't trusted to stop.
const MAX_ANSWER_BYTES: usize = 24 * 1024 * 1024;

/// The alert server's host name, as devices sign it: lowercase, with a port only if it isn't
/// the default one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerAddress {
    host: String,
    is_loopback: bool,
}

impl ServerAddress {
    /// `host` or `host:port`, nothing else. This computer's own addresses are reached over
    /// HTTP, for a server run while developing; everything else over HTTPS.
    /// [`Error::InvalidAddress`] if it is anything else.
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
    /// The server certainly didn't get the request.
    NotSent,
    /// The connection broke or timed out, so the server may have carried it out.
    Lost,
}

/// Sends one request once. [`HttpWire`] is the real one; tests put their own around it to lose
/// answers.
pub trait Wire: Send + Sync {
    fn send(&self, request: WireRequest) -> BoxFuture<'_, Result<WireAnswer, WireError>>;
}

pub struct HttpWire {
    address: ServerAddress,
    client: reqwest::Client,
}

impl HttpWire {
    pub fn new(address: ServerAddress) -> Result<Self> {
        // Process-wide and settable once, so losing the race to another caller is fine.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let client = reqwest::Client::builder()
            .user_agent(concat!("Daze/", env!("CARGO_PKG_VERSION")))
            .https_only(!address.is_loopback)
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(TOTAL_TIMEOUT)
            // The signature is for one path at one host. Being sent elsewhere is never right.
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
        // The library's own errors contain the address with its IDs, so they stop here.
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

/// Why a call failed, and whether it may have been carried out nevertheless.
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

/// Makes the body from the request to sign, which has none yet.
type MakeBody<'a> = &'a (dyn Fn(&RequestToSign<'_>) -> Vec<u8> + Send + Sync);

/// Signs, sends and tries again.
pub(crate) struct Transport {
    host: String,
    wire: Arc<dyn Wire>,
    runtime: Runtime,
    /// How far the server's clock is ahead of this device's, once the server has complained.
    /// Only for signing: believing it anywhere else would let the server stretch deadlines.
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

    /// For what may already be gone.
    pub async fn delete_if_there(&self, keys: &DeviceKeys, path: &str) -> Call<()> {
        match self.delete(keys, path).await {
            Err(failure) if failure.is(ErrorCode::NotFound) => Ok(()),
            done => done,
        }
    }

    /// For a request that is answered with an empty body.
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
                        // Something on the way sent it twice, and the first copy counted.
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
                    // A request that ran into the server's time limit may have been carried out.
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

    /// Doubles every time, and then takes between half and all of it, so that devices that were
    /// cut off together don't come back together.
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

/// An answer that doesn't parse came after the request was carried out.
pub(crate) fn parse<T: DeserializeOwned>(body: &[u8]) -> Call<T> {
    serde_json::from_slice(body).map_err(|_| Failure {
        error: Error::UnexpectedAnswer,
        code: None,
        uncertain: true,
    })
}

/// Something between here and the server may answer in its own words. Its status still says
/// whether to try again.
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
