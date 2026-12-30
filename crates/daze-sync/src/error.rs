//! Sync client error types.

use daze_core::platform::SecretError;
use daze_proto::{ErrorBody, ErrorCode};

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Sync client error. No variant message embeds keys, IDs, user input, or raw server
/// error text, so every error is safe to log.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// Device is not signed into a sync account.
    #[error("sync is not set up on this device")]
    NotSetUp,
    #[error("sync is already set up on this device")]
    AlreadySetUp,

    /// Server could not be reached. Queued operations remain pending where supported.
    #[error("server unreachable")]
    Offline,
    /// Server is overloaded, rate-limiting, or temporarily unavailable.
    #[error("server is busy")]
    Busy { retry_after: Option<u32> },
    /// Another device is rotating the account key; completes within seconds.
    #[error("account key rotation in progress")]
    Frozen { retry_after: Option<u32> },
    /// Server response violated the protocol contract.
    #[error("unexpected server response")]
    UnexpectedAnswer,
    /// Unhandled server error code (typically a client/server bug).
    #[error("server refused request: {0:?}")]
    Refused(ErrorCode),
    /// Server rejected this device's signature (account deleted or server hostname mismatch).
    #[error("server does not recognize this device")]
    NotRecognized,

    /// Server claims this device was removed without a signed roster confirming it.
    /// Retain local state until the user explicitly confirms [`crate::SyncClient::forget`].
    #[error("server reports device was removed from account")]
    DeviceRemoved,
    /// Signed device roster no longer contains this device (confirmed removal).
    #[error("device was removed from the account")]
    RemovedFromRoster,
    /// Account key was rotated by an unknown device or while joining. Local data stays
    /// intact; forget and re-pair to rejoin.
    #[error("device must be paired again")]
    PairAgain,
    /// **Security alarm.** The server's device list does not descend from this device's
    /// trusted list (rolled back, forged, or unreadable). Continue operating, refuse to
    /// approve new devices, and warn the user. [`crate::SyncClient::plan_removal`] can
    /// repair the list; if that also fails with this error, re-pair this device.
    #[error("device list does not descend from trusted list")]
    RosterNotTrusted,

    #[error("invalid invite code")]
    InvalidInvite,
    #[error("invalid recovery key format")]
    RecoveryKeyFormat,
    #[error("recovery key checksum mismatch")]
    RecoveryKeyTypo,
    /// Well-formed, but no account matches it (it may have been replaced).
    #[error("unknown recovery key")]
    RecoveryKeyUnknown,
    /// Confirmation groups do not match the generated recovery key.
    #[error("recovery key mismatch")]
    RecoveryKeyMismatch,

    #[error("pairing code expired")]
    PairingExpired,
    /// Not a Daze pairing code, intended for the other device type, or this device's own code.
    #[error("invalid pairing code for this device")]
    WrongCode,
    /// Device clocks differ by more than one minute.
    #[error("device clocks differ by too much")]
    ClocksDisagree,
    /// **Security alarm.** Another device claimed the pairing code first. Direct the user
    /// to inspect the device list on the displaying device and remove unrecognized devices.
    #[error("pairing code already used by another device")]
    PairingCodeUsed,
    /// **Security alarm.** Pairing response did not originate from a device that observed
    /// the code. No secrets were shared; generate a new code.
    #[error("invalid pairing response")]
    PairingNotGenuine,
    /// Pairing session has already completed or failed; start a new one.
    #[error("pairing session ended")]
    PairingOver,

    /// Signed device roster is at maximum capacity; only removals fit. Pairing is blocked,
    /// though recovery may still succeed.
    #[error("device list is full")]
    DeviceListFull,
    #[error("too large to sync")]
    TooLarge,
    /// Account reached the server's calendar alert-set limit; retrying will not succeed.
    #[error("too many calendars with alerts")]
    TooManyCalendars,
    /// Removal requires a new recovery key; see [`crate::Removal::recovery`].
    #[error("new recovery key required for removal")]
    NewRecoveryKeyNeeded,
    /// Removal preserves the current recovery key, so supplying a new key is rejected to
    /// prevent the user from recording an unused key.
    #[error("removal does not require a new recovery key")]
    RecoveryKeyNotNeeded,
    /// Server address was not a valid `host` or `host:port`.
    #[error("invalid sync server hostname")]
    InvalidAddress,
    /// Record was written by a newer Daze version in a schema this version cannot safely edit.
    #[error("newer version of Daze required")]
    NeedsUpdate,

    /// Keychain is temporarily unavailable (e.g., before first unlock). Retry later and
    /// never treat this as signed out.
    #[error("secret storage is unavailable")]
    SecretsUnavailable,
    #[error("secret storage failed")]
    SecretsFailed,
    /// Persisted Keychain or database sync state is corrupted.
    #[error("stored sync data is damaged")]
    Damaged,
    /// Host database error; message is supplied by the host and must not contain user data.
    #[error("failed to persist sync state: {0}")]
    State(String),
    /// Cryptographic verification or decryption failed.
    #[error("cryptographic check failed: {0}")]
    Crypto(daze_crypto::Error),
}

impl Error {
    /// Returns true if this error indicates possible tampering requiring a user alert.
    pub fn is_alarm(&self) -> bool {
        matches!(
            self,
            Self::PairingCodeUsed | Self::PairingNotGenuine | Self::RosterNotTrusted
        )
    }

    /// Returns true if retrying the same call later may succeed without state changes.
    pub fn is_temporary(&self) -> bool {
        matches!(
            self,
            Self::Offline | Self::Busy { .. } | Self::Frozen { .. } | Self::SecretsUnavailable
        )
    }

    pub(crate) fn from_server(error: &ErrorBody) -> Self {
        let retry_after = error.retry_after;
        match error.code {
            ErrorCode::BadSignature => Self::NotRecognized,
            ErrorCode::DeviceRemoved => Self::DeviceRemoved,
            ErrorCode::InvalidInvite => Self::InvalidInvite,
            // Next call will observe the new generation and fetch the rotated key first.
            ErrorCode::RotationInProgress | ErrorCode::StaleGeneration => {
                Self::Frozen { retry_after }
            }
            ErrorCode::PairingExpired => Self::PairingExpired,
            ErrorCode::TooLarge => Self::TooLarge,
            ErrorCode::RateLimited | ErrorCode::Internal | ErrorCode::Unavailable => {
                Self::Busy { retry_after }
            }
            code => Self::Refused(code),
        }
    }
}

impl From<daze_crypto::Error> for Error {
    fn from(error: daze_crypto::Error) -> Self {
        use daze_crypto::Error as E;
        match error {
            E::RosterNotTrusted => Self::RosterNotTrusted,
            E::RosterFull => Self::DeviceListFull,
            E::CodeExpired => Self::PairingExpired,
            E::WrongCode => Self::WrongCode,
            E::ClockSkew => Self::ClocksDisagree,
            E::RecoveryKeyFormat => Self::RecoveryKeyFormat,
            E::RecoveryKeyChecksum => Self::RecoveryKeyTypo,
            other => Self::Crypto(other),
        }
    }
}

impl From<daze_core::Error> for Error {
    // Omit inner message text so user data cannot leak into logs.
    fn from(error: daze_core::Error) -> Self {
        Self::State(
            match error {
                daze_core::Error::Database(_) => "database error",
                daze_core::Error::NotFound(_) => "not found",
                _ => "engine error",
            }
            .to_owned(),
        )
    }
}

impl From<SecretError> for Error {
    // Omit platform error strings to avoid logging uncontrolled OS messages.
    fn from(error: SecretError) -> Self {
        match error {
            SecretError::Unavailable(_) => Self::SecretsUnavailable,
            SecretError::Failed(_) => Self::SecretsFailed,
        }
    }
}
