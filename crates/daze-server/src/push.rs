//! Push transport abstraction.

use std::fmt;
use std::pin::Pin;

use daze_proto::{AlertId, MAX_PUSH_BYTES, Push, PushEnvironment, Sensitive, UnixSeconds};

pub type PushFuture<'a> = Pin<Box<dyn Future<Output = Result<(), PushError>> + Send + 'a>>;

/// Outbound push transport implemented by [`crate::apns::ApnsClient`].
pub trait Pusher: Send + Sync + 'static {
    /// Must complete well within [`crate::sender::LEASE_SECONDS`].
    fn push(&self, push: OutgoingPush) -> PushFuture<'_>;
}

/// Outbound push message conforming to the APNs header table in [`daze_proto::push`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutgoingPush {
    pub token: Sensitive,
    pub environment: PushEnvironment,
    pub kind: PushKind,
    pub priority: u8,
    pub expiration: UnixSeconds,
    pub collapse_id: Option<String>,
    /// Stable per delivery across retries (used by APNs for logging only, not deduplication).
    pub apns_id: [u8; 16],
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushKind {
    Alert,
    Background,
}

/// Error returned when a serialized push exceeds APNs's 4096-byte payload limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PayloadTooLarge;

fn payload(push: &Push) -> Result<Vec<u8>, PayloadTooLarge> {
    let payload = serde_json::to_vec(push).expect("a push has only text keys");
    if payload.len() > MAX_PUSH_BYTES {
        return Err(PayloadTooLarge);
    }
    Ok(payload)
}

impl OutgoingPush {
    pub(crate) fn alert(
        token: Sensitive,
        environment: PushEnvironment,
        apns_id: [u8; 16],
        alert_id: AlertId,
        expires_at: UnixSeconds,
        push: &Push,
    ) -> Result<Self, PayloadTooLarge> {
        Ok(Self {
            token,
            environment,
            kind: PushKind::Alert,
            priority: 10,
            expiration: expires_at,
            collapse_id: Some(alert_id.to_string()),
            apns_id,
            payload: payload(push)?,
        })
    }

    pub(crate) fn background(
        token: Sensitive,
        environment: PushEnvironment,
        collapse_id: Option<&str>,
        now: UnixSeconds,
        push: &Push,
    ) -> Result<Self, PayloadTooLarge> {
        Ok(Self {
            token,
            environment,
            kind: PushKind::Background,
            priority: 5,
            expiration: now + 60 * 60,
            collapse_id: collapse_id.map(str::to_owned),
            apns_id: *uuid::Uuid::new_v4().as_bytes(),
            payload: payload(push)?,
        })
    }
}

/// Classified push delivery failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushError {
    /// Device token is no longer active (as of `since`, if reported by APNs). Clear the token.
    Unregistered { since: Option<UnixSeconds> },
    /// Token is invalid for the targeted APNs environment (typically a dev/prod mismatch).
    /// Clear the token and log an error.
    BadToken,
    /// Permanent APNs rejection; do not retry.
    Rejected { reason: Reason },
    /// Transient rejection; delivery definitely did not occur and should be retried.
    Temporary {
        reason: Reason,
        /// Backoff hint from APNs `Retry-After` header, in seconds.
        retry_after: Option<u32>,
    },
    /// Server APNs credentials or configuration rejected; retry with backoff until fixed.
    Misconfigured { reason: Reason },
    /// Connection failed or timed out after the request may have been transmitted; delivery
    /// status is unknown.
    Unknown { reason: Reason },
}

/// Sanitized APNs or transport reason string safe for logging (max 64 ASCII letters).
#[derive(Clone, PartialEq, Eq)]
pub struct Reason(String);

impl Reason {
    pub fn new(text: &str) -> Self {
        Self(
            text.chars()
                .filter(char::is_ascii_alphabetic)
                .take(64)
                .collect(),
        )
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
