//! Engine error types.

/// Unified error type returned by the engine and mapped to Swift by `daze-ffi`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("unknown time zone: {0}")]
    UnknownTimeZone(String),
    #[error("invalid time: {0}")]
    InvalidTime(String),
    #[error("invalid repeat rule: {0}")]
    InvalidRecurrence(String),
    #[error("invalid calendar data: {0}")]
    InvalidData(String),
    /// Validation failure on an event draft, identifying the offending field.
    #[error("invalid event: {message}")]
    InvalidDraft { field: DraftField, message: String },
    #[error("not found: {0}")]
    NotFound(String),
    #[error("this calendar can't be changed: {0}")]
    ReadOnly(String),
    #[error("database error: {0}")]
    Database(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("{0}")]
    Other(String),
}

/// Identifies which part of an event draft failed validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftField {
    /// Multiple fields or no specific field.
    General,
    Calendar,
    Time,
    Repeat,
    Alerts,
    Url,
    Color,
    Guests,
    Attachments,
    /// Focus time, out of office, or working location details.
    Details,
}

impl Error {
    /// Returns the inner message without the variant prefix.
    pub fn into_message(self) -> String {
        match self {
            // Keep the prefix because the payload is only the zone name.
            Error::UnknownTimeZone(_) => self.to_string(),
            Error::InvalidTime(message)
            | Error::InvalidRecurrence(message)
            | Error::InvalidData(message)
            | Error::InvalidDraft { message, .. }
            | Error::NotFound(message)
            | Error::ReadOnly(message)
            | Error::Database(message)
            | Error::Network(message)
            | Error::Other(message) => message,
        }
    }

    /// Attaches a [`DraftField`] to validation errors; leaves non-validation and already
    /// attributed errors unchanged.
    pub(crate) fn about(self, field: DraftField) -> Self {
        match self {
            Error::UnknownTimeZone(_)
            | Error::InvalidTime(_)
            | Error::InvalidRecurrence(_)
            | Error::InvalidData(_) => Error::InvalidDraft {
                field,
                message: self.into_message(),
            },
            other => other,
        }
    }

    /// Infers a [`DraftField`] from the error variant for draft validation errors.
    pub(crate) fn about_draft(self) -> Self {
        let field = match self {
            Error::UnknownTimeZone(_) | Error::InvalidTime(_) => DraftField::Time,
            Error::InvalidRecurrence(_) => DraftField::Repeat,
            _ => DraftField::General,
        };
        self.about(field)
    }
}

pub type Result<T> = std::result::Result<T, Error>;
