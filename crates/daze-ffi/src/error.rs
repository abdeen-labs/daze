//! Error types exposed to Swift.

/// A failed engine call. Error messages are for logs and diagnostics; the UI
/// supplies its own user-facing copy per variant.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum DazeError {
    /// The calendar, event, rule, or alert no longer exists.
    #[error("not found: {message}")]
    NotFound { message: String },
    /// The calendar does not allow this modification.
    #[error("read-only: {message}")]
    ReadOnly { message: String },
    /// Invalid user input (for example, a malformed URL or an end time before start).
    /// `field` identifies the invalid event draft field; `General` elsewhere.
    #[error("invalid input: {message}")]
    InvalidInput { message: String, field: DraftField },
    /// The feed or server was unreachable or returned an error.
    #[error("network: {message}")]
    Network { message: String },
    /// The feed or server returned malformed or non-calendar data.
    #[error("invalid data: {message}")]
    InvalidData { message: String },
    /// Internal bug or corrupted database.
    #[error("internal: {message}")]
    Internal { message: String },
}

/// Identifies which section of an event draft or its extras failed validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DraftField {
    /// Unspecified or multiple fields.
    General,
    Calendar,
    /// Start time, end time, and time zones.
    Time,
    Repeat,
    Alerts,
    Url,
    Color,
    Guests,
    Attachments,
    /// Type-specific details (focus time, out of office, working location).
    Details,
}

impl DazeError {
    pub(crate) fn input(message: String) -> Self {
        DazeError::InvalidInput {
            message,
            field: DraftField::General,
        }
    }

    /// Attaches a specific `DraftField` to an `InvalidInput` error.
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
        // Strip the core error prefix since the variant already encodes the category.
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

/// Maps `InvalidData` to `InvalidInput` for calls whose only input is user-provided.
pub(crate) fn bad_input(error: daze_core::Error) -> DazeError {
    match error {
        daze_core::Error::InvalidData(message) => DazeError::input(message),
        other => other.into(),
    }
}

/// Converts alert-layer errors when routing through sync.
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

/// A failed sync account operation. `Offline`, `Busy`, and `SecretsUnavailable`
/// are transient and safe to retry later.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum SyncError {
    /// Engine was opened without a sync server configuration.
    #[error("sync server is not configured")]
    NoServer,
    /// This device is not signed into a sync account.
    #[error("not in an account")]
    NoAccount,
    #[error("already in an account")]
    AlreadyInAccount,

    #[error("offline")]
    Offline,
    /// Server is overloaded, unavailable, or another device is rotating the account key.
    #[error("server is busy")]
    Busy,
    /// Keychain is locked (for example, before first unlock after restart).
    #[error("secret storage is unavailable")]
    SecretsUnavailable,

    #[error("invalid invite code")]
    InvalidInvite,
    /// Incomplete or contains invalid characters.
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
    /// Removal requires a new recovery key before proceeding.
    #[error("new recovery key required")]
    NewRecoveryKeyNeeded,

    /// Pairing code expired or has already completed; generate a new one.
    #[error("pairing code expired")]
    PairingExpired,
    /// Not a Daze pairing code, or intended for the other device type.
    #[error("invalid pairing code for this device")]
    WrongCode,
    /// Device clocks differ by more than one minute.
    #[error("device clocks differ by too much")]
    ClocksDisagree,
    /// Security alarm: another device claimed the pairing code first.
    #[error("pairing code already used by another device")]
    PairingCodeUsed,
    /// Security alarm: pairing response came from a device that did not see the code.
    /// No secrets were shared.
    #[error("invalid pairing response")]
    PairingNotGenuine,

    /// Security alarm: see `SyncAttention::DeviceListAlarm`.
    #[error("device list cannot be trusted")]
    DeviceListNotTrusted,
    #[error("device list is full")]
    DeviceListFull,
    /// This device is no longer in the account; see `SyncState.attention` for details
    /// and offer to forget the account locally.
    #[error("device was removed from the account")]
    OutOfAccount,
    /// Another device uses a newer version of Daze.
    #[error("newer version of Daze required")]
    UpdateNeeded,
    #[error("too large")]
    TooLarge,

    /// Engine-level failure (for example, an alert whose event was deleted).
    #[error("engine: {message}")]
    Engine { message: String },
    /// Bug, corrupted state, or protocol violation by the server.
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
