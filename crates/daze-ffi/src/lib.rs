//! The one crate Swift sees. It exposes view-ready data and commands, never SQL rows
//! or provider JSON.

mod convert;
mod engine;
mod error;
mod google;
mod logging;
mod sync;
mod system_calendar;
mod types;

pub use engine::{DazeEngine, EngineListener, SecretStore};
pub use error::{DazeError, DraftField, SecretError, SyncError};
pub use google::*;
pub use sync::*;
pub use system_calendar::*;
pub use types::*;

uniffi::setup_scaffolding!();

/// The engine's version.
#[uniffi::export]
pub fn core_version() -> String {
    daze_core::version().to_string()
}
