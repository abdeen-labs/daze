//! Pairing sessions. See `daze_crypto::pairing` for both flows, device verification rules, and
//! security properties against a malicious server. The server acts as a timed relay.
//!
//! # Session lifecycle
//!
//! | Flow | Opened by | Claimed by | Approved by |
//! | --- | --- | --- | --- |
//! | `add_mac` | new Mac (newcomer) | — | iPhone in the account |
//! | `add_iphone` | Mac in the account | new iPhone (newcomer) | same Mac |
//!
//! The server enforces the following in the same transaction that mutates the session:
//!
//! - A claim or approval more than [`PAIRING_LIFETIME_SECONDS`] after the session opened
//!   (by server clock) returns `pairing_expired`.
//! - A session can be claimed at most once and approved at most once. Any second attempt
//!   returns `pairing_already_used`. If an iPhone receives this on a claim, the app must warn
//!   the user because another party may have scanned the QR code. Retrying the *same* request
//!   from the same device succeeds idempotently (for lost responses).
//! - The approved result remains readable for [`PAIRING_DELIVERY_GRACE_SECONDS`] after
//!   expiration, after which the session is deleted and returns `not_found`.

use serde::{Deserialize, Serialize};

use crate::{
    AccountId, DeviceKeys, EncryptedRecord, Invalid, NewDevice, PairingProof, PairingSessionId,
    Platform, PutRecord, SealedAccountKey, UnixSeconds, check,
};

pub const PAIRING_LIFETIME_SECONDS: i64 = 5 * 60;
pub const PAIRING_DELIVERY_GRACE_SECONDS: i64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairingFlow {
    AddMac,
    AddIphone,
}

/// `POST /v1/pairing`. Must be called before displaying the QR code (whose secret is never
/// sent to the server). Returns `already_exists` if the session ID is already in use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenPairingRequest {
    pub session_id: PairingSessionId,
    pub flow: PairingFlow,
    /// The new Mac for `add_mac` (request signed by these keys). Absent for `add_iphone`, which
    /// is opened by an existing member. Rate-limited per client address since no account is
    /// required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<NewDevice>,
}

impl OpenPairingRequest {
    pub fn validate(&self) -> Result<(), Invalid> {
        match (self.flow, &self.device) {
            (PairingFlow::AddMac, Some(device)) => check(
                device.platform == Platform::Macos,
                "device",
                "must be a Mac",
            ),
            (PairingFlow::AddMac, None) => check(false, "device", "is needed to add a Mac"),
            (PairingFlow::AddIphone, device) => {
                check(device.is_none(), "device", "is not known yet")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenPairingResponse {
    /// By the server's clock. For information; the devices keep their own time.
    pub expires_at: UnixSeconds,
}

/// `POST /v1/pairing/{session_id}/claim` (`add_iphone` flow): submits the new iPhone's keys
/// and HMAC proof. The server relays them without being able to verify the proof.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimPairingRequest {
    pub device: NewDevice,
    pub proof: PairingProof,
}

impl ClaimPairingRequest {
    pub fn validate(&self) -> Result<(), Invalid> {
        check(
            self.device.platform == Platform::Ios,
            "device",
            "must be an iPhone",
        )
    }
}

/// `POST /v1/pairing/{session_id}/approve`, signed by a member. Atomically registers the new
/// device in the approver's account, updates the roster, and stores the sealed account key for
/// the new device to collect.
///
/// - `device` must match the keys stored on the session, or returns `invalid_request`. In
///   `add_iphone`, only the member that opened the session may approve.
/// - `generation` must be current (`stale_generation`) and the roster base version must match
///   (`stale_version`). Neither error consumes the session: fetch and verify the current roster
///   or account key, then retry `approve` for the same scanned code.
/// - A device already registered in this account is accepted so a pairing whose final response
///   was lost can be retried. A device registered in another account returns `already_exists`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovePairingRequest {
    pub device: NewDevice,
    pub generation: u32,
    pub approver: DeviceKeys,
    pub sealed_key: SealedAccountKey,
    /// Updated roster containing the new device's signed entry, to which `sealed_key` is bound.
    pub roster: PutRecord,
}

impl ApprovePairingRequest {
    pub fn validate(&self) -> Result<(), Invalid> {
        self.device.validate()?;
        self.roster.validate()
    }
}

/// `GET /v1/pairing/{session_id}`. Polled by both parties (roughly once per second while the
/// QR code is displayed). Any caller other than the two session parties receives `not_found`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
#[expect(
    clippy::large_enum_variant,
    reason = "returned once per response, never in a collection"
)]
pub enum PairingStatus {
    /// No claim or approval has been submitted yet.
    Open,
    /// `add_iphone` only. Hide the QR code immediately. The keys and proof are verified by the
    /// Mac that opened the session; the iPhone also observes this state while waiting.
    Claimed {
        device: NewDevice,
        proof: PairingProof,
    },
    /// Delivered to the joining device once approved; the device is now registered.
    Approved {
        account_id: AccountId,
        approver: DeviceKeys,
        sealed_key: SealedAccountKey,
        /// Current roster at read time. The joining device must not trust `sealed_key` until
        /// this roster passes `ReceivedKey::finish`, verifying both devices are present.
        roster: EncryptedRecord,
    },
    /// Returned to the approving device after approval completes.
    Completed,
}
