//! End-to-end encryption for Daze: pure synchronous functions with no I/O.
//!
//! The server stores and relays outputs of this crate without being able to read them. The
//! server is modeled as active and malicious: it may read, swap, replay, reorder, withhold, or
//! fabricate any message it handles. While it can deny service, it must not learn event text,
//! rules, or settings, nor trick a device into accepting data not authored by a member device.
//!
//! # Keys
//!
//! | Key | Derived from | Purpose |
//! | --- | --- | --- |
//! | Account key | 32 random bytes | root key for the next three |
//! | Alert key | HKDF, `daze alert key v1` | [`AlertKey`]: alert payloads |
//! | Record key | HKDF, `daze record key v1` | [`RecordKey`]: rules, settings, local calendars, roster |
//! | ID key | HKDF, `daze id key v1` | [`IdKey`]: opaque alert, calendar, and record IDs |
//! | Device keys | 2 × 32 random bytes | [`DeviceKeys`]: Ed25519 signing, X25519 sealing |
//! | Recovery key | 20 random bytes | root key for the next three |
//! | Recovery sealing key | HKDF, `daze recovery sealing key v1` | X25519 recipient for backup copy |
//! | Recovery login key | HKDF, `daze recovery login key v1` | Ed25519 key for recovery login |
//! | Recovery PSK | HKDF, `daze recovery psk v1` | authenticates the backup copy as device-originated |
//! | Pairing secret | 32 random bytes, QR code only | root key for the next two |
//! | Claim key | HKDF, `daze pairing claim key v1` | HMAC binding a new iPhone's keys to the QR secret |
//! | Grant PSK | HKDF, `daze pairing grant psk v1` | proves the account key came from the QR code holder |
//!
//! HKDF uses HKDF-SHA256 with the label as `info` and 32-byte output. Salt is empty except for
//! the two pairing keys, which use the session ID as salt.
//!
//! Each account key carries a generation number starting at 1. Removing a device advances the
//! generation ([`Rotation`]). Key recipients are determined by the [`roster`], a device-signed
//! log that the server cannot forge or modify.
//!
//! # Encodings
//!
//! Every value that is hashed, signed, MACed, or passed as associated data is encoded as a
//! *field list*: each field is prefixed by its byte length as big-endian `u64`, and the first
//! field is a domain-separation label unique to the operation, making encodings injective.
//! `daze_core::alerts::alert_id` uses the same encoding. All integers are big-endian.
//!
//! | Sealed blob | Layout |
//! | --- | --- |
//! | Record or alert | version `1`, generation `u32`, nonce 24, ciphertext, tag 16 |
//! | Account key for a device | version `1`, generation `u32`, sender device ID 16, HPKE `enc` 32, ciphertext 88, signature 64 |
//! | Account key for recovery | version `1`, generation `u32`, HPKE `enc` 32, ciphertext 88 |
//!
//! | Associated data | Fields |
//! | --- | --- |
//! | Record | `daze record v1`, account ID 16, record ID 16, version `u64`, generation `u32` |
//! | Alert | `daze alert v1`, account ID 16, calendar ID 16, alert ID 16, version `u64`, generation `u32` |
//!
//! # Version binding guarantees and limits
//!
//! Binding the version in associated data prevents the server from relabeling an old
//! ciphertext as a newer version. However, the server can still serve an older ciphertext with
//! its original version, so clients must record the highest version seen per record and reject
//! rollbacks. A newly joined device has no prior state to compare against and cannot detect
//! initial rollbacks.

#![forbid(unsafe_code)]

pub mod account;
pub mod alert;
pub mod auth;
pub mod device;
mod encoding;
pub mod ids;
pub mod pairing;
mod random;
pub mod record;
pub mod recovery;
pub mod roster;
pub mod rotation;
mod seal;
mod secret;
pub mod share;

pub use account::{ACCOUNT_KEY_LEN, AccountKey, AlertKey, IdKey, ONE_OFF_CALENDAR_KEY, RecordKey};
pub use alert::{
    ALERT_BUCKETS, AlertPayload, AlertTiming, EventRef, EventTime, MAX_SEALED_ALERT_LEN,
};
pub use auth::{MAX_CLOCK_SKEW_SECONDS, NONCE_RETENTION_SECONDS, RequestToSign};
pub use device::{DeviceKeys, DevicePublicKeys};
pub use ids::{AccountId, AlertId, CalendarId, DeviceId, PairingSessionId, RecordId};
pub use rand_core::CryptoRng;
pub use random::{OsRandom, os_random};
pub use record::{RecordContent, RecordKind};
pub use recovery::{
    RECOVERY_GROUPS, RecoveredKey, RecoveryKey, RecoveryRecipient, WRAPPED_ACCOUNT_KEY_LEN,
    WrappedAccountKey, verify_recovery_login,
};
pub use roster::{
    AcceptedRepair, AddedBy, Confirmed, ConfirmedRoster, IncompleteRemoval, MAX_DEVICE_NAME_LEN,
    ROSTER_PIN_LEN, RecoveryChange, RemovalPlan, RosterDevice, RosterEntry, RosterEvent, RosterPin,
    Untrusted, VerifiedRoster, WronglyRemoved,
};
pub use rotation::{ResealedAlert, ResealedRecord, Rotation};
pub use seal::SEAL_OVERHEAD;
pub use share::{ReceivedKey, SEALED_ACCOUNT_KEY_LEN, SealedAccountKey};

pub type Result<T> = std::result::Result<T, Error>;

/// Cryptographic error. No variant embeds secret material, and decryption errors do not
/// distinguish which authentication check failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("malformed data")]
    Malformed,
    #[error("unsupported format version {0}")]
    UnsupportedVersion(u8),
    /// The blob was encrypted under a different account key generation. Fetch the current key
    /// or decrypt with the matching generation's key.
    #[error("sealed under key generation {found}, not {expected}")]
    WrongGeneration { expected: u32, found: u32 },
    /// Wrong key, tampered ciphertext, or mismatched associated data.
    #[error("decryption failed")]
    CannotOpen,
    #[error("invalid signature or proof")]
    BadSignature,
    /// Account key was sent by a device not present in the trusted roster.
    #[error("unknown sender device")]
    UnknownSender,
    /// Roster violated structural or authorization invariants.
    #[error("invalid device roster")]
    InvalidRoster,
    /// Roster is internally valid but does not descend from this device's pinned history
    /// (rollback or fork). Keep the current roster and warn the user.
    #[error("device roster does not descend from trusted roster")]
    RosterNotTrusted,
    #[error("device not in roster or confirmation list mismatch")]
    NotInRoster,
    #[error("invalid public key")]
    InvalidPublicKey,
    #[error("pairing code expired")]
    CodeExpired,
    /// Code is for the opposite pairing flow or was scanned by the device that generated it.
    #[error("pairing code type mismatch")]
    WrongCode,
    /// Timestamp differs too far from this device's clock.
    #[error("clock skew exceeds limit")]
    ClockSkew,
    /// Recovery key text has missing, extra, or invalid characters.
    #[error("invalid recovery key format")]
    RecoveryKeyFormat,
    #[error("recovery key checksum mismatch")]
    RecoveryKeyChecksum,
    /// Roster has reached its size or member limit for this entry type. Device removals remain
    /// permitted.
    #[error("device roster full")]
    RosterFull,
    /// Content decrypted cleanly but its embedded ID does not match the storage ID. A member
    /// with the key may have placed it there to shadow the legitimate item; skip it.
    #[error("record ID mismatch")]
    Misplaced,
    #[error("value exceeds maximum length")]
    TooLong,
    #[error("key generation limit exhausted")]
    GenerationExhausted,
}
