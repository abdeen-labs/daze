//! Accounts, their devices, and recovery.

use serde::{Deserialize, Serialize};

use crate::{
    AccountId, Bytes, DeviceId, EncryptedRecord, Invalid, PublicKey, PutRecord, SealedAccountKey,
    Sensitive, Signature, UnixSeconds, WrappedAccountKey, check,
};

/// Device platform. Only iOS devices receive alert pushes; macOS devices receive Google
/// change notifications immediately, while iOS devices receive coalesced notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Macos,
    Ios,
    /// Unrecognized platform from a newer protocol version. Valid only when received, never in
    /// requests.
    #[serde(other)]
    Unknown,
}

/// Device public keys matching `daze_crypto::DevicePublicKeys`. The server must reject any
/// keys that type rejects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceKeys {
    /// Ed25519 public key used to verify request signatures.
    pub signing: PublicKey,
    /// X25519 public key to which other devices encrypt the account key.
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

/// `POST /v1/accounts`, signed by the first device. All fields are stored in one transaction,
/// starting the account at key generation 1.
///
/// Idempotent when retried with the same account ID and device keys (e.g. after a lost
/// response). Reusing an account ID with different keys, or reusing keys registered in any
/// account, returns `already_exists`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateAccountRequest {
    pub account_id: AccountId,
    /// Required while invites are enabled. Missing, invalid, or used codes return
    /// `invalid_invite`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invite_code: Option<Sensitive>,
    pub device: NewDevice,
    pub recovery: RecoverySetup,
    /// Initial roster containing only this device, with `base_version == 0`. The server records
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
    /// Current account key generation. If higher than this device's generation, fetch
    /// `GET /v1/devices/me/key`.
    pub generation: u32,
    /// True when a device has been removed and the account key has not yet been rotated. Any
    /// member device observing this should initiate rotation; see [`crate::StartRotationRequest`].
    pub rotation_needed: bool,
}

/// Exceeds the maximum number of devices a roster can contain over its lifetime, ensuring that
/// even if [`DevicesResponse::removed`] is truncated, any unlisted device still appears in it.
pub const MAX_REMOVED_DEVICES: usize = 2000;

/// `GET /v1/devices`.
///
/// `devices` is server-reported only. **Never encrypt an account key to a device solely because
/// it appears in this list**, as the server could inject its own. Device names, keys, inviter,
/// and timestamps must come from the verified `roster`. A device present only in `devices`
/// logged in with the recovery key: it is either still appending itself to the roster or
/// unauthorized (in which case the recovery key must be replaced).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicesResponse {
    pub devices: Vec<Device>,
    /// Same as [`AccountResponse::rotation_needed`], read from the same snapshot.
    pub rotation_needed: bool,
    /// Devices removed since the recovery key was last replaced (including signed-out devices),
    /// oldest first, capped at [`MAX_REMOVED_DEVICES`]. Rotations that keep the recovery key do
    /// not clear this list.
    ///
    /// Any device that was never in `roster` indicates a removed unauthorized device that may
    /// still know the recovery key; **the user must replace the recovery key**. Another device may
    /// have removed it, so this list is the only signal. The server is not trusted beyond this
    /// hint: omitting an entry leaves the intrusion unnoticed (no worse than having no list),
    /// and fabricating an entry only prompts an unnecessary recovery key replacement; the server
    /// cannot cause a device to retain a key that the signed roster invalidates.
    pub removed: Vec<DeviceId>,
    /// Current roster record, whose version is the roster version.
    pub roster: EncryptedRecord,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: DeviceId,
    pub platform: Platform,
    pub added_at: UnixSeconds,
    /// Whether the device has a registered push token.
    pub has_push_token: bool,
}

/// `PUT /v1/devices/me/push-token`. Replaces this device's push registration. Any other device
/// holding the same token and environment has its token cleared (indicating an app reinstall).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushRegistration {
    /// APNs device token in lowercase hexadecimal.
    pub token: Sensitive,
    pub environment: PushEnvironment,
}

/// Target APNs environment. Xcode builds receive development tokens; TestFlight and App Store
/// builds receive production tokens.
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
        // APNs does not guarantee a fixed token length (currently 32 bytes).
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

/// `GET /v1/devices/me/key`: returns the account key sealed to this device during the most
/// recent rotation, or `not_found` if no rotation has occurred since this device joined.
///
/// Decrypt with `SealedAccountKey::open_rotated` against the previously trusted roster, then
/// verify `roster` with `ReceivedKey::finish`. Keys sealed during pairing are never served by
/// this endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RotatedKeyResponse {
    pub generation: u32,
    pub sealed_key: SealedAccountKey,
    /// Current roster, sealed under the new key.
    pub roster: EncryptedRecord,
}

/// `PUT /v1/recovery`: replaces the recovery key; the previous key is invalidated immediately.
/// Fails with `stale_version` if the roster has changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaceRecoveryRequest {
    pub recovery: RecoverySetup,
    /// Roster containing the signed entry setting the new recovery key.
    pub roster: PutRecord,
}

impl ReplaceRecoveryRequest {
    pub fn validate(&self) -> Result<(), Invalid> {
        self.roster.validate()
    }
}

/// Server-side recovery key metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoverySetup {
    /// Ed25519 public key used to authenticate recovery login. Unique across all accounts
    /// since recovery login looks up the account by this key.
    pub login_key: PublicKey,
    /// Backup copy of the account key wrapped for the recovery key.
    pub wrapped_key: WrappedAccountKey,
    /// Account key generation wrapped inside `wrapped_key`. Must match the account's current
    /// generation, or fails with `stale_generation`.
    pub generation: u32,
}

/// `POST /v1/recovery/login`: registers a new device using only the recovery key.
///
/// Signed twice: by the new device as usual, and by the recovery login key
/// (`daze_crypto::verify_recovery_login`). The server verifies both signatures and registers
/// the device. An unknown login key and an invalid signature both return `bad_signature`.
/// Retrying with the same device succeeds idempotently.
///
/// The device then unwraps the backup key, verifies the roster, appends itself to the roster
/// (`RecoveredKey::finish`), and uploads the updated roster via `POST /v1/records`. If
/// interrupted before completing that upload, the user enters the recovery key again. The app
/// should offer to remove any lost devices.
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
    /// Current roster record.
    pub roster: EncryptedRecord,
}

/// HMAC proof binding a new iPhone's public keys to the pairing secret.
pub type PairingProof = Bytes<32>;
