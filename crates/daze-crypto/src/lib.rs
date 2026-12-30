//! Daze's end-to-end encryption: pure functions with no I/O and no async.
//!
//! The server stores and forwards what this crate produces and must be able to read none of
//! it. The server is treated as hostile: it may read, swap, replay, reorder, withhold or
//! invent anything it handles. It can always refuse service; it must not learn event text,
//! rules or settings, and must not get a device to accept data that a device of the account
//! didn't write.
//!
//! # Keys
//!
//! | Key | Made from | Used for |
//! | --- | --- | --- |
//! | Account key | 32 random bytes | parent of the next three |
//! | Alert key | HKDF, `daze alert key v1` | [`AlertKey`]: alert text |
//! | Record key | HKDF, `daze record key v1` | [`RecordKey`]: rules, settings, local calendars, the roster |
//! | ID key | HKDF, `daze id key v1` | [`IdKey`]: opaque alert, calendar and record IDs |
//! | Device keys | 2 × 32 random bytes | [`DeviceKeys`]: Ed25519 to sign, X25519 to receive |
//! | Recovery key | 20 random bytes | parent of the next three |
//! | Recovery sealing key | HKDF, `daze recovery sealing key v1` | X25519: receives the backup copy |
//! | Recovery login key | HKDF, `daze recovery login key v1` | Ed25519: signs in with no device left |
//! | Recovery PSK | HKDF, `daze recovery psk v1` | proves the backup copy came from a device |
//! | Pairing secret | 32 random bytes, only in the QR code | parent of the next two |
//! | Claim key | HKDF, `daze pairing claim key v1` | HMAC with which a new iPhone vouches for its keys |
//! | Grant PSK | HKDF, `daze pairing grant psk v1` | proves the account key came from whoever saw the code |
//!
//! HKDF is HKDF-SHA256 with the label as `info` and 32 bytes of output. The salt is empty,
//! except for the two pairing keys, where it is the session ID.
//!
//! An account key has a generation number, starting at 1. Removing a device makes the next
//! generation ([`Rotation`]). Which devices get it is decided by the [`roster`], a log that
//! devices sign and the server can't change.
//!
//! # Encodings
//!
//! Everything hashed, signed, MACed or used as associated data is a *field list*: every
//! field is preceded by its length in bytes as a big-endian `u64`, and the first field is a
//! label unique to the purpose. Two different lists can therefore never encode to the same
//! bytes. It is the encoding `daze_core::alerts::alert_id` uses. All integers are big-endian.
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
//! # What binding a version does and doesn't do
//!
//! The server can't relabel an old ciphertext as a newer version. It can still serve an old
//! ciphertext with its true, old version, so clients must remember the highest version they
//! have seen for each record and refuse to go back. A device that has just joined has
//! nothing to compare with, so it can't detect that.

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

/// Why something was refused. No variant carries secret data, and failures to open don't say
/// which check failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("the data is malformed")]
    Malformed,
    #[error("format version {0} is not supported")]
    UnsupportedVersion(u8),
    /// The blob belongs to another generation of the account key. Fetch the current key, or
    /// open it with the key of that generation.
    #[error("sealed under key generation {found}, not {expected}")]
    WrongGeneration { expected: u32, found: u32 },
    /// Wrong key, altered data, or data that belongs somewhere else.
    #[error("the data could not be opened")]
    CannotOpen,
    #[error("the signature or proof is not valid")]
    BadSignature,
    /// The account key was sent by a device this one doesn't know.
    #[error("the sender is not a known device")]
    UnknownSender,
    /// The roster breaks its own rules: an entry out of place or by someone who wasn't allowed.
    #[error("the device roster is not valid")]
    InvalidRoster,
    /// The roster is sound but lacks what this device already trusts: it is an old one, or
    /// another history. Keep the one in use and warn the user.
    #[error("the device roster is not a continuation of the trusted one")]
    RosterNotTrusted,
    #[error("the device is not in the roster, or the list is not the one to confirm")]
    NotInRoster,
    #[error("the public key is not valid")]
    InvalidPublicKey,
    #[error("the pairing code has expired")]
    CodeExpired,
    /// The code starts the other pairing flow, or was scanned by the device that made it.
    #[error("the pairing code is for something else")]
    WrongCode,
    /// The timestamp is too far from this device's clock.
    #[error("the clocks differ by too much")]
    ClockSkew,
    /// A recovery key with a missing, extra or impossible character.
    #[error("the recovery key is incomplete or has an invalid character")]
    RecoveryKeyFormat,
    #[error("the recovery key has a typo")]
    RecoveryKeyChecksum,
    /// The roster has no room for this kind of entry anymore. Removing devices still works.
    #[error("the device roster is full")]
    RosterFull,
    /// The content is genuine but belongs under another ID. Someone with the key put it here,
    /// perhaps to have it take the place of the real one: leave it out and go on.
    #[error("the data is stored under an ID that isn't its own")]
    Misplaced,
    #[error("a value is too long")]
    TooLong,
    #[error("no more key generations are available")]
    GenerationExhausted,
}
