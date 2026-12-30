/// What went wrong, and on which side.
#[derive(Debug, Clone, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Engine(#[from] daze_core::Error),
    #[error(transparent)]
    Sync(#[from] daze_sync::Error),
    /// The app was opened without a server.
    #[error("this copy of Daze has no alert server")]
    NoServer,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl From<Error> for daze_sync::Error {
    fn from(error: Error) -> Self {
        match error {
            Error::Engine(error) => error.into(),
            Error::Sync(error) => error,
            Error::NoServer => Self::NotSetUp,
        }
    }
}
