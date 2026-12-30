//! What the server asks of a push service, whoever provides it.

use std::fmt;
use std::pin::Pin;

use daze_proto::{AlertId, MAX_PUSH_BYTES, Push, PushEnvironment, Sensitive, UnixSeconds};

pub type PushFuture<'a> = Pin<Box<dyn Future<Output = Result<(), PushError>> + Send + 'a>>;

/// Sends pushes. [`crate::apns::ApnsClient`] is the real one.
pub trait Pusher: Send + Sync + 'static {
    /// Must end well within [`crate::sender::LEASE_SECONDS`].
    fn push(&self, push: OutgoingPush) -> PushFuture<'_>;
}

/// One push to one device, with the values of the table in [`daze_proto::push`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutgoingPush {
    pub token: Sensitive,
    pub environment: PushEnvironment,
    pub kind: PushKind,
    pub priority: u8,
    pub expiration: UnixSeconds,
    pub collapse_id: Option<String>,
    /// The same for every attempt at one delivery. Apple uses it in reports only and doesn't
    /// recognize a repeated push by it.
    pub apns_id: [u8; 16],
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushKind {
    Alert,
    Background,
}

/// A payload over Apple's limit. The contract's sizes rule it out.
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

/// Why a push wasn't accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushError {
    /// The app is gone from the device, as of `since` if Apple says. Drop the token.
    Unregistered { since: Option<UnixSeconds> },
    /// The token doesn't exist on this one of Apple's servers, which usually means that it was
    /// registered for the wrong one. Drop the token and say so in the log.
    BadToken,
    /// This push will never be accepted. Give up.
    Rejected { reason: Reason },
    /// Not accepted now, and certainly not delivered. Try again.
    Temporary {
        reason: Reason,
        /// Seconds, if Apple said how long to wait.
        retry_after: Option<u32>,
    },
    /// Like `Temporary`, but caused by the server's own key or settings, which someone has to
    /// fix.
    Misconfigured { reason: Reason },
    /// The connection broke or timed out after the request may have been sent. The push may
    /// have been delivered.
    Unknown { reason: Reason },
}

/// A short code for the log: Apple's own, or one of ours for connection trouble. Never longer
/// than 64 characters and never anything but letters, so nothing private fits in.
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
