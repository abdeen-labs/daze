//! Pairing sessions. `daze_crypto::pairing` explains both flows, what each device checks,
//! and why the server can't interfere. The server is a mailbox with a clock.
//!
//! # A session's life
//!
//! | Flow | Opened by | Then | Then |
//! | --- | --- | --- | --- |
//! | `add_mac` | the new Mac, a newcomer | — | an iPhone in the account approves |
//! | `add_iphone` | a Mac in the account | the new iPhone claims | that Mac approves |
//!
//! The server must enforce, in the same transaction that changes the session:
//!
//! - A claim or approval later than [`PAIRING_LIFETIME_SECONDS`] after the session was opened,
//!   by the server's clock, is `pairing_expired`.
//! - A session is claimed at most once and approved at most once. A second try, by anyone, is
//!   `pairing_already_used`; the app must warn the user if it gets this for a claim, since
//!   someone else may have scanned the code. Repeating the *same* request by the same device
//!   succeeds, for a lost answer.
//! - The approved result can be read for [`PAIRING_DELIVERY_GRACE_SECONDS`] longer. After
//!   that the session is deleted and is `not_found`.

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

/// `POST /v1/pairing`. Send it before showing the code, whose secret never goes to the
/// server. A session ID that is in use is `already_exists`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenPairingRequest {
    pub session_id: PairingSessionId,
    pub flow: PairingFlow,
    /// The new Mac, for `add_mac`: signed by these keys. Absent for `add_iphone`, which a
    /// member opens. Limit how many sessions one address may open, as no account is needed.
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

/// `POST /v1/pairing/{session_id}/claim`, in the `add_iphone` flow: the new iPhone's keys
/// and its proof. The server passes them on. It can't check the proof.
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

/// `POST /v1/pairing/{session_id}/approve`, by a member. In one transaction the server
/// registers the new device in the approver's account, stores the roster and keeps the
/// encrypted key for the new device to collect.
///
/// - `device` must have the keys the session holds, or the request is `invalid_request`. In
///   `add_iphone` only the member that opened the session may approve.
/// - `generation` must be current (`stale_generation`), and the roster's base version too
///   (`stale_version`). Neither uses up the session. Fetch and
///   verify the current roster or account key, and call `approve` on the same scanned code
///   again.
/// - A device already in this account is accepted, so that a pairing whose last message got
///   lost can be repeated. One in another account is `already_exists`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovePairingRequest {
    pub device: NewDevice,
    pub generation: u32,
    pub approver: DeviceKeys,
    pub sealed_key: SealedAccountKey,
    /// The roster with the new device's signed entry. The encrypted key is tied to it.
    pub roster: PutRecord,
}

impl ApprovePairingRequest {
    pub fn validate(&self) -> Result<(), Invalid> {
        self.device.validate()?;
        self.roster.validate()
    }
}

/// `GET /v1/pairing/{session_id}`. Both devices poll it, about once a second while the code
/// is showing. Anyone but the two parties gets `not_found`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
#[expect(
    clippy::large_enum_variant,
    reason = "there is one per response, never a list of them"
)]
pub enum PairingStatus {
    /// Nobody has answered the code yet.
    Open,
    /// `add_iphone` only. Hide the code now. The keys and proof are for the Mac that opened
    /// the session, which verifies them; the iPhone gets this too, and just waits.
    Claimed {
        device: NewDevice,
        proof: PairingProof,
    },
    /// For the new device: everything it needs to join. It is now a member.
    Approved {
        account_id: AccountId,
        approver: DeviceKeys,
        sealed_key: SealedAccountKey,
        /// The roster, current when this is read. The device believes the key only once this
        /// has passed `ReceivedKey::finish`, which also finds both devices in it.
        roster: EncryptedRecord,
    },
    /// For the approving device, once it has approved.
    Completed,
}
