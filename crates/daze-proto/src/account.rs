//! Accounts, their devices, and recovery.

use serde::{Deserialize, Serialize};

use crate::{
    AccountId, Bytes, DeviceId, EncryptedRecord, Invalid, PublicKey, PutRecord, SealedAccountKey,
    Sensitive, Signature, UnixSeconds, WrappedAccountKey, check,
};

/// What kind of device it is. The server needs to know: only iPhones are sent alerts, Macs
/// are told of Google's notices at once, and iPhones get them combined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Macos,
    Ios,
    /// One this build doesn't know. Only ever received; never valid in a request.
    #[serde(other)]
    Unknown,
}

/// A device's public keys, as `daze_crypto::DevicePublicKeys` has them. The server must
/// refuse keys that type refuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceKeys {
    /// Ed25519. Checks the device's request signatures.
    pub signing: PublicKey,
    /// X25519. Other devices encrypt the account key to it.
    pub sealing: PublicKey,
}

/// A device to register.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewDevice {
    pub keys: DeviceKeys,
    pub platform: Platform,
}

impl NewDevice {
    pub fn validate(&self) -> Result<(), Invalid> {
        check(
            self.platform != Platform::Unknown,
            "platform",
            "not a known platform",
        )
    }
}

/// `POST /v1/accounts`, signed by the first device. Everything is stored in one transaction,
/// and the account starts at key generation 1.
///
/// Sending it again with the same account ID and the same device keys succeeds, for a client
/// that never got the answer. The same account ID with other keys is `already_exists`, and
/// so are keys that are registered in any account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateAccountRequest {
    pub account_id: AccountId,
    /// Needed until public release. A missing, wrong or used one is `invalid_invite`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invite_code: Option<Sensitive>,
    pub device: NewDevice,
    pub recovery: RecoverySetup,
    /// The roster, with only this device in it. Its base version is 0. The server remembers
    /// its record ID as the account's roster.
    pub roster: PutRecord,
}

impl CreateAccountRequest {
    pub fn validate(&self) -> Result<(), Invalid> {
        self.device.validate()?;
        check(
            self.invite_code
                .as_ref()
                .is_none_or(|code| (1..=64).contains(&code.0.len())),
            "invite_code",
            "must have 1 to 64 bytes",
        )?;
        self.roster.validate()?;
        check(self.roster.base_version == 0, "roster", "must be new")
    }
}

/// `GET /v1/account`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountResponse {
    pub account_id: AccountId,
    /// The account key's current generation. If it is higher than the device's own, fetch
    /// `GET /v1/devices/me/key`.
    pub generation: u32,
    /// A device was removed and the account key hasn't been replaced since. Any device that
    /// sees this should do it; see [`crate::StartRotationRequest`].
    pub rotation_needed: bool,
}

/// More than a roster has room for, over its whole life. So if [`DevicesResponse::removed`] is
/// cut short, there is still a device in it that the roster never listed.
pub const MAX_REMOVED_DEVICES: usize = 2000;

/// `GET /v1/devices`.
///
/// `devices` is only what the server says. **A client must never encrypt an account key to a
/// device because it is in this list**: the server could have added its own. Names, keys, who
/// added a device and when all come from `roster`, once verified. A device that is only in
/// `devices` is either one whose recovery was interrupted or an intruder; offer to remove it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicesResponse {
    pub devices: Vec<Device>,
    /// As in [`AccountResponse`], but from the same moment as the rest.
    pub rotation_needed: bool,
    /// The devices removed since the recovery key was last replaced, signed out ones included,
    /// oldest first and at most [`MAX_REMOVED_DEVICES`]. A rotation that keeps the recovery key
    /// doesn't clear it.
    ///
    /// One that `roster` never listed is an intruder that is gone but may still know the
    /// recovery key, and **the user needs a new one**. Another device may have removed it, and
    /// nothing else here would tell. The server isn't trusted with more than that: if it leaves
    /// one out, the intruder goes unnoticed, as it would without this list; if it makes one up,
    /// the user is asked for a new recovery key needlessly. It can't make a device keep a key
    /// that the signed roster says has to go.
    pub removed: Vec<DeviceId>,
    /// The current roster, whose version is the roster version.
    pub roster: EncryptedRecord,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: DeviceId,
    pub platform: Platform,
    pub added_at: UnixSeconds,
    /// Whether the server can push to it.
    pub has_push_token: bool,
}

/// `PUT /v1/devices/me/push-token`. Replaces the device's previous registration. If another
/// device has the same token and environment, it loses it: the app was reinstalled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushRegistration {
    /// The APNs device token in lowercase hexadecimal.
    pub token: Sensitive,
    pub environment: PushEnvironment,
}

/// Which of Apple's servers the token works with. Builds run from Xcode get development
/// tokens; TestFlight and App Store builds get production ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PushEnvironment {
    /// `api.sandbox.push.apple.com`
    Development,
    /// `api.push.apple.com`
    Production,
}

impl PushRegistration {
    pub fn validate(&self) -> Result<(), Invalid> {
        let token = self.token.0.as_bytes();
        // Apple doesn't fix the length, only that it may change. Today it is 32 bytes.
        check(
            (32..=512).contains(&token.len()) && token.len().is_multiple_of(2),
            "token",
            "must have 16 to 256 bytes",
        )?;
        check(
            token
                .iter()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
            "token",
            "must be lowercase hexadecimal",
        )
    }
}

/// `GET /v1/devices/me/key`: the account key that the last rotation encrypted to this device.
/// `not_found` if there has been none since the device was added.
///
/// The device opens it with `SealedAccountKey::open_rotated`, against the roster it already
/// trusts, and then `roster` with `ReceivedKey::finish`. An account key from a pairing is never served here; it only opens during the pairing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RotatedKeyResponse {
    pub generation: u32,
    pub sealed_key: SealedAccountKey,
    /// The current roster, sealed under the new key.
    pub roster: EncryptedRecord,
}

/// `PUT /v1/recovery`: replaces the recovery key. The old one stops working at once. Fails
/// with `stale_version` if the roster has changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaceRecoveryRequest {
    pub recovery: RecoverySetup,
    /// The roster with the signed entry that sets the new recovery key.
    pub roster: PutRecord,
}

impl ReplaceRecoveryRequest {
    pub fn validate(&self) -> Result<(), Invalid> {
        self.roster.validate()
    }
}

/// The server's side of a recovery key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoverySetup {
    /// The Ed25519 key that recovery signs in with. Unique across all accounts, because a
    /// login finds its account by it.
    pub login_key: PublicKey,
    /// The backup copy of the account key.
    pub wrapped_key: WrappedAccountKey,
    /// The generation of the key in it. Must be the account's current one, or
    /// `stale_generation`.
    pub generation: u32,
}

/// `POST /v1/recovery/login`: a new device enters the account with only the recovery key.
///
/// The request is signed twice: as usual by the new device, and by the recovery login key
/// (`daze_crypto::verify_recovery_login`). The server checks both, and registers the device.
/// An unknown login key and a bad signature are the same `bad_signature`. Repeating the login
/// with the same device succeeds.
///
/// The device then opens the backup copy, verifies the roster and adds itself to it
/// (`RecoveredKey::finish`), and writes it with `POST /v1/records`. If it is interrupted
/// before that, the user enters the recovery key again. The app should offer to remove the
/// devices that were lost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryLoginRequest {
    pub login_key: PublicKey,
    pub login_signature: Signature,
    pub device: NewDevice,
}

impl RecoveryLoginRequest {
    pub fn validate(&self) -> Result<(), Invalid> {
        self.device.validate()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryLoginResponse {
    pub account_id: AccountId,
    pub generation: u32,
    pub wrapped_key: WrappedAccountKey,
    /// The current roster.
    pub roster: EncryptedRecord,
}

/// The HMAC with which a new iPhone vouches for its keys.
pub type PairingProof = Bytes<32>;
