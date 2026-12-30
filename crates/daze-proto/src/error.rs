//! Standard error response format.

use serde::{Deserialize, Serialize};

use crate::UnixSeconds;

/// Body of every non-2xx HTTP response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorResponse {
    pub error: ErrorBody,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// Machine-readable error code for client logic.
    pub code: ErrorCode,
    /// Developer-facing English diagnostic message. Never displayed to users, never parsed by
    /// clients, and never echoes request data.
    pub message: String,
    /// Present with `clock_skew`: current server timestamp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_time: Option<UnixSeconds>,
    /// Present with `stale_generation`: current account key generation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u32>,
    /// Present with `stale_revision` and `stale_version`: current revision or version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<u64>,
    /// Present with `rate_limited`, `rotation_in_progress`, and `unavailable`: seconds to wait.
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

/// Stable error codes whose semantics do not change. New variants may be added; clients
/// encountering an unrecognized code should fall back to the HTTP status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// Request failed to parse or violated validation rules. Client bug; do not retry.
    InvalidRequest,
    /// Signature headers are missing or invalid, or the device is unknown.
    BadSignature,
    /// Request timestamp differs from server time by more than two minutes. Re-sign using
    /// `server_time`.
    ClockSkew,
    /// Nonce was previously used. Re-sign with a fresh nonce.
    Replayed,
    /// Device was removed from its account. Stop syncing and notify the user. Do not erase
    /// local data without confirmation, as this claim comes from the untrusted server.
    DeviceRemoved,
    InvalidInvite,
    NotFound,
    AlreadyExists,
    /// Roster has changed. Verify the current roster and reapply the change. Ordinary record
    /// writes return [`crate::PutRecordResult::Stale`] instead.
    StaleVersion,
    /// Alert set has changed. Restart publishing from a fresh calendar sync.
    StaleRevision,
    /// Account key was rotated. Fetch the new key and re-encrypt.
    StaleGeneration,
    /// Account writes are temporarily frozen during key rotation. Retry after `retry_after`.
    RotationInProgress,
    /// See [`crate::CommitRotationRequest`].
    DeviceSetMismatch,
    PairingExpired,
    PairingAlreadyUsed,
    /// Request body or aggregate size exceeds a limit.
    TooLarge,
    RateLimited,
    Internal,
    Unavailable,
    /// Unrecognized error code from a newer server version. Never sent.
    #[serde(other)]
    Unknown,
}

impl ErrorCode {
    /// HTTP status code corresponding to this error.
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
