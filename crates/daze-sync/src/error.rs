//! The one error type of this crate.

use daze_core::platform::SecretError;
use daze_proto::{ErrorBody, ErrorCode};

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// What can go wrong. No variant's text contains a key, an ID or anything a user wrote, and
/// none repeats what the server said, so all of them may be logged.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// This device isn't in an account.
    #[error("sync is not set up on this device")]
    NotSetUp,
    #[error("sync is already set up on this device")]
    AlreadySetUp,

    /// The server couldn't be reached. Whatever was asked for is still queued, if it can be.
    #[error("the server could not be reached")]
    Offline,
    /// The server is having trouble or has had too many requests.
    #[error("the server is busy")]
    Busy { retry_after: Option<u32> },
    /// Another device is replacing the account key. It takes seconds.
    #[error("the account key is being replaced")]
    Frozen { retry_after: Option<u32> },
    /// The answer isn't one the contract allows.
    #[error("the server gave an unexpected answer")]
    UnexpectedAnswer,
    /// A refusal that no variant here is about. Most are bugs.
    #[error("the server refused the request: {0:?}")]
    Refused(ErrorCode),
    /// The server doesn't know this device's signature: the account was deleted, or the app is
    /// built for another host name.
    #[error("the server does not recognize this device")]
    NotRecognized,

    /// The server says this device was removed. Tell the user, and keep everything until they
    /// agree to [`crate::SyncClient::forget`]: the server could be lying.
    #[error("the server says this device was removed from the account")]
    DeviceRemoved,
    /// The signed roster no longer has this device. Another device removed it; that is certain.
    #[error("this device was removed from the account")]
    RemovedFromRoster,
    /// The account key was replaced by a device this one has never heard of, or while it was
    /// joining. Pairing again is the way back; local data stays.
    #[error("this device has to be paired again")]
    PairAgain,
    /// **An alarm.** The server's device list isn't a continuation of the one this device
    /// trusts. It is an old one, or somebody's own, or unreadable. Keep working, don't approve
    /// devices, and warn the user. [`crate::SyncClient::plan_removal`] can repair the list. If it
    /// fails with this too, this device has no list to go on from: pair it again.
    #[error("the device list is not a continuation of the trusted one")]
    RosterNotTrusted,

    #[error("the invite code is not valid")]
    InvalidInvite,
    #[error("the recovery key is incomplete or has a character that cannot be in one")]
    RecoveryKeyFormat,
    #[error("the recovery key has a typo")]
    RecoveryKeyTypo,
    /// Well formed, but no account has it. It may have been replaced.
    #[error("no account has this recovery key")]
    RecoveryKeyUnknown,
    /// What the user typed back isn't what was shown.
    #[error("that is not what the recovery key says")]
    RecoveryKeyMismatch,

    #[error("the pairing code has expired")]
    PairingExpired,
    /// Not a Daze code, for the other kind of device, or this device's own.
    #[error("that is not a code this device can use")]
    WrongCode,
    /// The two devices' clocks disagree by over a minute.
    #[error("the clocks of the two devices disagree")]
    ClocksDisagree,
    /// **An alarm.** Someone else answered the code first. Tell the user to look at the device
    /// list on the device that showed it and to remove what they don't recognize.
    #[error("the pairing code was already used by another device")]
    PairingCodeUsed,
    /// **An alarm.** The answer to the code didn't come from a device that saw it. Nothing was
    /// shared. Make a new code.
    #[error("the answer to the pairing code is not genuine")]
    PairingNotGenuine,
    /// This code has done its work or failed. Make a new one.
    #[error("the pairing is over")]
    PairingOver,

    /// A device that was in the account wrote so much into the signed device list that nothing
    /// but removals fits anymore. No device can be paired; recovering may still work.
    #[error("the device list is full")]
    DeviceListFull,
    #[error("too large to sync")]
    TooLarge,
    /// The account can't have alerts for any more calendars. Trying again won't help.
    #[error("the account has alerts for too many calendars")]
    TooManyCalendars,
    /// The removal can't go ahead without a new recovery key; see [`crate::Removal::recovery`].
    #[error("the removal needs a new recovery key")]
    NewRecoveryKeyNeeded,
    /// The removal keeps the present recovery key, so a new one would never open anything. Tell
    /// the user that the old one still counts.
    #[error("the removal doesn't replace the recovery key")]
    RecoveryKeyNotNeeded,
    /// The app was given something else than a host name, with a port or without.
    #[error("that is not the host name of an alert server")]
    InvalidAddress,
    /// The record was written by a newer version of Daze in a form this one can't change
    /// without losing something.
    #[error("a newer version of Daze is needed to change this")]
    NeedsUpdate,

    /// The Keychain can't be read now, such as before the first unlock. Try again later, and
    /// never take it to mean that there is no account.
    #[error("secret storage is unavailable")]
    SecretsUnavailable,
    #[error("secret storage failed")]
    SecretsFailed,
    /// What the Keychain or the database holds makes no sense.
    #[error("stored sync data is damaged")]
    Damaged,
    /// The app's database failed. The text is the app's own; keep user data out of it.
    #[error("the sync state could not be stored: {0}")]
    State(String),
    /// Something from the server or another device didn't pass a check.
    #[error("a cryptographic check failed: {0}")]
    Crypto(daze_crypto::Error),
}

impl Error {
    /// Whether somebody may be tampering, so that the user has to be told.
    pub fn is_alarm(&self) -> bool {
        matches!(
            self,
            Self::PairingCodeUsed | Self::PairingNotGenuine | Self::RosterNotTrusted
        )
    }

    /// Whether the same call may well succeed a little later, with nothing changed.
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
            // The next call notices the new key and fetches it first.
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

/// For an app whose database is the engine's.
impl From<daze_core::Error> for Error {
    // Without the message, which could quote what the user wrote.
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
    // The platform's text is left out: it isn't ours to vouch for.
    fn from(error: SecretError) -> Self {
        match error {
            SecretError::Unavailable(_) => Self::SecretsUnavailable,
            SecretError::Failed(_) => Self::SecretsFailed,
        }
    }
}
