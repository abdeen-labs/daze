//! The one shape every error has.

use serde::{Deserialize, Serialize};

use crate::UnixSeconds;

/// The body of every response that isn't a 2xx.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorResponse {
    pub error: ErrorBody,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// What a client acts on.
    pub code: ErrorCode,
    /// For a developer reading a log, in English. Never shown to the user, never parsed, and
    /// never repeats data from the request.
    pub message: String,
    /// With `clock_skew`: the server's time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_time: Option<UnixSeconds>,
    /// With `stale_generation`: the current one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u32>,
    /// With `stale_revision` and `stale_version`: the current revision or version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<u64>,
    /// With `rate_limited`, `rotation_in_progress` and `unavailable`: seconds to wait.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after: Option<u32>,
}

impl ErrorResponse {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            error: ErrorBody {
                code,
                message: message.into(),
                server_time: None,
                generation: None,
                current: None,
                retry_after: None,
            },
        }
    }
}

/// Stable: a code never changes its meaning. New ones may be added, so a client that meets
/// one it doesn't know goes by the HTTP status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// It doesn't parse or breaks a rule. A bug in the client; don't retry.
    InvalidRequest,
    /// The signature headers are missing or wrong, or the device is unknown.
    BadSignature,
    /// The timestamp is off by over two minutes. Sign again using `server_time`.
    ClockSkew,
    /// The nonce was used before. Sign again with a new one.
    Replayed,
    /// This device was removed from its account. Stop syncing and tell the user. Don't erase
    /// anything without asking: only the server says so, and the server isn't trusted.
    DeviceRemoved,
    InvalidInvite,
    NotFound,
    AlreadyExists,
    /// The roster has changed. Verify the current one and make the change again. For ordinary
    /// writes the answer is [`crate::PutRecordResult::Stale`] instead.
    StaleVersion,
    /// The alert set has changed. Start publishing over, with a new sync.
    StaleRevision,
    /// The account key was replaced. Fetch the new one and seal again.
    StaleGeneration,
    /// The account is frozen for a moment. Try again after `retry_after`.
    RotationInProgress,
    /// See [`crate::CommitRotationRequest`].
    DeviceSetMismatch,
    PairingExpired,
    PairingAlreadyUsed,
    /// The body, or what it adds up to, is over a limit.
    TooLarge,
    RateLimited,
    Internal,
    Unavailable,
    /// One this build doesn't know. Never sent.
    #[serde(other)]
    Unknown,
}

impl ErrorCode {
    /// The HTTP status that goes with it.
    pub const fn status(self) -> u16 {
        match self {
            Self::InvalidRequest => 400,
            Self::BadSignature | Self::ClockSkew | Self::Replayed => 401,
            Self::DeviceRemoved | Self::InvalidInvite => 403,
            Self::NotFound => 404,
            Self::AlreadyExists
            | Self::StaleVersion
            | Self::StaleRevision
            | Self::StaleGeneration
            | Self::RotationInProgress
            | Self::DeviceSetMismatch
            | Self::PairingAlreadyUsed => 409,
            Self::PairingExpired => 410,
            Self::TooLarge => 413,
            Self::RateLimited => 429,
            Self::Internal | Self::Unknown => 500,
            Self::Unavailable => 503,
        }
    }
}
