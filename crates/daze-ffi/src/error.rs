//! What Swift sees when a call fails.

/// A failed call. The messages are for logs and bug reports; the app shows its own wording
/// for each case.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum DazeError {
    /// The calendar, event, rule or alert no longer exists.
    #[error("not found: {message}")]
    NotFound { message: String },
    /// The calendar doesn't allow this change.
    #[error("read-only: {message}")]
    ReadOnly { message: String },
    /// Something the user entered can't be used: a bad URL, an end before a start. `field` is
    /// the part of an event's draft to correct. Everywhere else it is `General`.
    #[error("invalid input: {message}")]
    InvalidInput { message: String, field: DraftField },
    /// A feed or server couldn't be reached, or answered with an error.
    #[error("network: {message}")]
    Network { message: String },
    /// The feed or server answered with something that isn't calendar data.
    #[error("invalid data: {message}")]
    InvalidData { message: String },
    /// A bug or a damaged database.
    #[error("internal: {message}")]
    Internal { message: String },
}

/// The parts of a draft, with its extras, that can be refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DraftField {
    /// None of the others, or more than one.
    General,
    Calendar,
    /// The start, the end and their time zones.
    Time,
    Repeat,
    Alerts,
    Url,
    Color,
    Guests,
    Attachments,
    /// What makes the event focus time, time away or a working location.
    Details,
}

impl DazeError {
    pub(crate) fn input(message: String) -> Self {
        DazeError::InvalidInput {
            message,
            field: DraftField::General,
        }
    }

    /// Says which part of a draft couldn't be read.
    pub(crate) fn about(self, field: DraftField) -> Self {
        match self {
            DazeError::InvalidInput { message, .. } => DazeError::InvalidInput { message, field },
            other => other,
        }
    }
}

impl From<daze_core::Error> for DazeError {
    fn from(error: daze_core::Error) -> Self {
        use daze_core::Error as Core;
        // The kind of error is in the case already, so the message goes without it.
        match error {
            Core::InvalidDraft { field, message } => DazeError::InvalidInput {
                message,
                field: field.into(),
            },
            Core::InvalidTime(_) | Core::InvalidRecurrence(_) | Core::UnknownTimeZone(_) => {
                DazeError::input(error.into_message())
            }
            Core::NotFound(message) => DazeError::NotFound { message },
            Core::ReadOnly(message) => DazeError::ReadOnly { message },
            Core::Network(message) => DazeError::Network { message },
            Core::InvalidData(message) => DazeError::InvalidData { message },
            Core::Database(message) | Core::Other(message) => DazeError::Internal { message },
        }
    }
}

/// For calls whose only data comes from the user, where data that can't be used is their
/// input and not something a feed sent.
pub(crate) fn bad_input(error: daze_core::Error) -> DazeError {
    match error {
        daze_core::Error::InvalidData(message) => DazeError::input(message),
        other => other.into(),
    }
}

/// For the calls about alerts, which go through sync when there is an account.
impl From<daze_app::Error> for DazeError {
    fn from(error: daze_app::Error) -> Self {
        match error {
            daze_app::Error::Engine(error) => bad_input(error),
            daze_app::Error::Sync(error @ daze_sync::Error::InvalidAddress) => {
                DazeError::input(error.to_string())
            }
            other => DazeError::Internal {
                message: other.to_string(),
            },
        }
    }
}

/// A failed call about the account. `Offline`, `Busy` and `SecretsUnavailable` pass: the same
/// call may succeed a little later.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum SyncError {
    /// Daze was opened without a server.
    #[error("no alert server is configured")]
    NoServer,
    /// This device isn't in an account.
    #[error("not in an account")]
    NoAccount,
    #[error("already in an account")]
    AlreadyInAccount,

    #[error("offline")]
    Offline,
    /// The server has trouble or too much to do, or another device is replacing the account key.
    #[error("the server is busy")]
    Busy,
    /// The Keychain can't be read, such as before the first unlock after a restart.
    #[error("secret storage is unavailable")]
    SecretsUnavailable,

    #[error("the invite code is not valid")]
    InvalidInvite,
    /// It is incomplete, or has a character that can't be in one.
    #[error("not a recovery key")]
    RecoveryKeyFormat,
    #[error("the recovery key has a typo")]
    RecoveryKeyTypo,
    /// It is well formed, but no account has it. It may have been replaced.
    #[error("no account has this recovery key")]
    RecoveryKeyUnknown,
    /// What the user typed isn't what the key that they wrote down says.
    #[error("the recovery key does not match")]
    RecoveryKeyMismatch,
    /// The removal can't go ahead without a new one.
    #[error("a new recovery key is needed")]
    NewRecoveryKeyNeeded,

    /// The code is too old or has done its work. Make a new one.
    #[error("the pairing code is over")]
    PairingExpired,
    /// Not a code of Daze, or one for the other kind of device.
    #[error("not a code this device can use")]
    WrongCode,
    /// The clocks of the two devices differ by over a minute.
    #[error("the clocks of the devices disagree")]
    ClocksDisagree,
    /// An alarm: another device used the code first.
    #[error("the pairing code was used by another device")]
    PairingCodeUsed,
    /// An alarm: the answer to the code came from a device that hasn't seen it. Nothing was
    /// shared.
    #[error("the answer to the pairing code is not genuine")]
    PairingNotGenuine,

    /// An alarm: see `SyncAttention.device_list_alarm`.
    #[error("the device list can not be trusted")]
    DeviceListNotTrusted,
    #[error("the device list is full")]
    DeviceListFull,
    /// This device is out; `SyncState.attention` says how. Offer to forget the account here.
    #[error("this device is not in the account anymore")]
    OutOfAccount,
    /// Another device has a newer version of Daze.
    #[error("a newer version of Daze is needed")]
    UpdateNeeded,
    #[error("too large")]
    TooLarge,

    /// Something in the engine, such as an alert whose event is gone.
    #[error("engine: {message}")]
    Engine { message: String },
    /// A bug, damaged data, or a server that doesn't keep to the rules.
    #[error("internal: {message}")]
    Internal { message: String },
}

impl From<daze_sync::Error> for SyncError {
    fn from(error: daze_sync::Error) -> Self {
        use daze_sync::Error as E;
        match error {
            E::NotSetUp => Self::NoAccount,
            E::AlreadySetUp => Self::AlreadyInAccount,
            E::Offline => Self::Offline,
            E::Busy { .. } | E::Frozen { .. } => Self::Busy,
            E::SecretsUnavailable => Self::SecretsUnavailable,
            E::InvalidInvite => Self::InvalidInvite,
            E::RecoveryKeyFormat => Self::RecoveryKeyFormat,
            E::RecoveryKeyTypo => Self::RecoveryKeyTypo,
            E::RecoveryKeyUnknown => Self::RecoveryKeyUnknown,
            E::RecoveryKeyMismatch => Self::RecoveryKeyMismatch,
            E::NewRecoveryKeyNeeded => Self::NewRecoveryKeyNeeded,
            E::PairingExpired | E::PairingOver => Self::PairingExpired,
            E::WrongCode => Self::WrongCode,
            E::ClocksDisagree => Self::ClocksDisagree,
            E::PairingCodeUsed => Self::PairingCodeUsed,
            E::PairingNotGenuine => Self::PairingNotGenuine,
            E::RosterNotTrusted => Self::DeviceListNotTrusted,
            E::DeviceListFull => Self::DeviceListFull,
            E::NotRecognized | E::DeviceRemoved | E::RemovedFromRoster | E::PairAgain => {
                Self::OutOfAccount
            }
            E::NeedsUpdate => Self::UpdateNeeded,
            E::TooLarge => Self::TooLarge,
            E::UnexpectedAnswer
            | E::Refused(_)
            | E::InvalidAddress
            | E::RecoveryKeyNotNeeded
            | E::TooManyCalendars
            | E::SecretsFailed
            | E::Damaged
            | E::State(_)
            | E::Crypto(_) => Self::Internal {
                message: error.to_string(),
            },
        }
    }
}

impl From<daze_app::Error> for SyncError {
    fn from(error: daze_app::Error) -> Self {
        match error {
            daze_app::Error::NoServer => Self::NoServer,
            daze_app::Error::Sync(error) => error.into(),
            daze_app::Error::Engine(error) => Self::Engine {
                message: error.into_message(),
            },
        }
    }
}

/// A failure in the app's secret storage (the Keychain).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum SecretError {
    /// The store can't be read right now, such as before the first unlock after a restart.
    #[error("secret storage is unavailable: {message}")]
    Unavailable { message: String },
    #[error("secret storage failed: {message}")]
    Failed { message: String },
}

impl From<uniffi::UnexpectedUniFFICallbackError> for SecretError {
    fn from(error: uniffi::UnexpectedUniFFICallbackError) -> Self {
        SecretError::Failed {
            message: error.reason,
        }
    }
}

impl From<SecretError> for daze_core::platform::SecretError {
    fn from(error: SecretError) -> Self {
        match error {
            SecretError::Unavailable { message } => Self::Unavailable(message),
            SecretError::Failed { message } => Self::Failed(message),
        }
    }
}
