//! The one error type the engine returns.

/// Everything that can go wrong inside the engine. `daze-ffi` maps this to what Swift sees.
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
    /// A draft of an event that can't be saved, and the part of it to change.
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

/// The parts of a draft, with its extras, that can be refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftField {
    /// None of the others, or more than one.
    General,
    Calendar,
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

impl Error {
    /// The message alone, without what kind of error it is.
    pub fn into_message(self) -> String {
        match self {
            // Only a name, which says nothing without the kind.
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

    /// Says which part of a draft was refused. Errors that aren't about what was entered, and
    /// those that name a part already, stay as they are.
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

    /// The same for a draft whose refused part follows from the kind of error.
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
